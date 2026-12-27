//! Studio insert rack. Only interaction state lives here; the chain, parameter
//! values and bypass state are always read from the current history snapshot.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use rizz_core::edit::DeviceTarget;
use rizz_core::params::{ParamDesc, ParamUnit};
use rizz_core::{BuiltinKind, DeviceId, DeviceKind, DeviceSlot, Document};
use rizz_engine::mix::v2::{Patch, Tap};
use rizzdaw_rune::design::{CAPTION, Direction, LABEL, NUMBER, SECTION, Tokens};
use rizzdaw_rune::mixer::{Action as MixerAction, Strip as MixerStrip};
use rune::{
    Align, Color, El, LineCap, Phase, ScrollSpec, Shape, Side, TextStyle, canvas, col, el, row,
    spacer, text,
};

use super::{Studio, art::Style, board};

#[cfg(test)]
#[path = "fx/compact_tests.rs"]
mod compact_tests;
#[path = "fx/eq.rs"]
mod eq;
#[path = "eq_plot.rs"]
pub(crate) mod eq_plot;
#[cfg(not(feature = "workspace-experimental"))]
#[path = "eq_response.rs"]
mod eq_response;
#[path = "fx/exact.rs"]
pub(super) mod exact;
#[path = "fx/forge_button.rs"]
mod forge_button;
#[cfg(test)]
#[path = "fx/rotary_tests.rs"]
mod rotary_tests;

/// Shared crossover-graph interaction state plus the host-side controller
/// gesture that makes one pointer drag one undo entry.
#[cfg(feature = "workspace-experimental")]
#[derive(Default)]
pub(super) struct MultibandState {
    pub(super) ui: crate::workspace_ui::multiband::MultibandUi,
    gesture: Option<MultibandGesture>,
}

#[cfg(feature = "workspace-experimental")]
struct MultibandGesture {
    gesture_id: u64,
    multiband: String,
    target: DeviceTarget,
    device: DeviceId,
    key: &'static str,
    start: Arc<Document>,
}

#[derive(Default)]
pub struct State {
    master: bool,
    library_search: rune::TextEdit,
    forge_source: forge_button::SourceCache,
    source: std::cell::RefCell<Option<(Selection, Source)>>,
    pub(super) device: Option<DeviceId>,
    folded: Option<DeviceId>,
    card_reveal: Option<DeviceId>,
    /// The inspector whose measured control rows exceed its viewport.
    overflow: Option<DeviceId>,
    band: usize,
    eq: eq::State,
    #[cfg(feature = "workspace-experimental")]
    multiband: MultibandState,
    param_drag: Option<ParamDrag>,
    entry: Option<exact::Entry>,
    wheel: Option<exact::Wheel>,
    /// Insertion gap a board drag hovers over, in pre-drop chain indices.
    pub(super) insertion: Option<usize>,
    /// Device currently dragged on the pedalboard (dimmed at its old seat).
    pub(super) dragging: Option<DeviceId>,
    /// Horizontal scroll offset of the pedalboard strip, mirrored from the
    /// viewport so drop targeting can map pointer x into content space.
    pub(super) board_scroll: Rc<Cell<f32>>,
    /// Node the board should scroll into view once it is measured. Set when
    /// the selection changes; cleared when the reveal request fires.
    pub(super) reveal: Option<DeviceId>,
    /// Open right-click menu for one pedalboard node. The menu is local to the
    /// rack so it can share the board's target-chain and lock semantics without
    /// routing through the arrangement's clip context menu.
    pub(super) board_menu: Option<board::NodeMenu>,
    /// Open source picker for a device key input. The popup is mounted outside
    /// the clipped pedal enclosure but anchors to this device's KEY badge.
    pub(super) key_menu: Option<DeviceId>,
    /// Reducer state for the transfer display mounted in the tall Shaper
    /// pedal. The model itself is derived from live device parameters.
    #[cfg(feature = "workspace-experimental")]
    transfer_ui: crate::workspace_ui::transfer::TransferUi,
}

// A source belongs to the selected clip, not necessarily the whole track.
// In particular a Strings print is still a Strings part, and a drum rack
// with no hits is still a rack. Never infer the instrument from a name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    NoTrack,
    Forge,
    UnsupportedForge,
    #[cfg(feature = "manifold-experimental")]
    Strings,
    #[cfg(feature = "manifold-experimental")]
    UnsupportedStrings,
    Drums,
    UnavailableDrums(&'static str),
    Synth,
    Pattern,
    Audio,
    Empty,
    Frozen,
    Locked,
}

#[derive(Clone)]
pub(super) struct Selection {
    doc: std::sync::Weak<Document>,
    revision: u64,
    track: usize,
    clip: usize,
}

impl Selection {
    pub(super) fn capture(s: &Studio) -> Self {
        Self {
            doc: Arc::downgrade(s.song.doc()),
            revision: s.song.ctl.document_revision(),
            track: s.track,
            clip: s.clip,
        }
    }

    pub(super) fn current(&self, s: &Studio) -> bool {
        self.doc.as_ptr() == Arc::as_ptr(s.song.doc())
            && self.revision == s.song.ctl.document_revision()
            && (self.track, self.clip) == (s.track, s.clip)
    }
}

pub(super) fn source(s: &Studio) -> Source {
    // Strings validation can inspect other tracks. Cache against the whole
    // snapshot, without retaining it or decoding recipes on playback frames.
    let mut cache = s.fx.source.borrow_mut();
    if let Some((selection, source)) = cache.as_ref()
        && selection.current(s)
    {
        return *source;
    }
    let result = selected_source(s);
    *cache = Some((Selection::capture(s), result));
    result
}

fn selected_source(s: &Studio) -> Source {
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return Source::NoTrack;
    };
    use forge_button::Status;
    let status = forge_button::status(s, Some(track), false);
    if status == Status::Local {
        return Source::Forge;
    }
    if status == Status::Unsupported {
        return Source::UnsupportedForge;
    }
    if rizz_engine::freeze::is_frozen(track) {
        return Source::Frozen;
    }
    #[cfg(feature = "manifold-experimental")]
    if crate::typing::native_candidate(track) {
        use rizzdaw_rune::controller::manifold::{Source as Part, inspect};
        match inspect(s.song.doc(), track.id(), true) {
            Ok(Part::Native(_)) => return Source::Strings,
            Ok(Part::Absent) => (),
            _ => return Source::UnsupportedStrings,
        }
    }
    if s.song.ctl.track_locked(track.id()).unwrap_or(true) {
        return Source::Locked;
    }
    let Some(clip) = track.clips().get(s.clip) else {
        return Source::Empty;
    };
    if let Some(rack) = drum_source(clip, || s.song.ctl.drum_rack(clip.id()).is_ok()) {
        rack
    } else if status == Status::Synth {
        Source::Synth
    } else if rizz_engine::freeze::has_pattern(clip) || !s.song.events(clip).is_empty() {
        Source::Pattern
    } else {
        Source::Audio
    }
}

// A rack's recipe identifies its source even when the controller cannot
// edit it. Never offer the compatibility WAV as an ordinary audio clip.
fn drum_source(clip: &rizz_core::Clip, editable: impl FnOnce() -> bool) -> Option<Source> {
    let fields: serde_json::Value = serde_json::from_str(clip.passthrough().as_json()?).ok()?;
    fields.get("org.rizzdaw.rack")?;
    Some(
        if fields["locked"] == true || fields["org.rizzdaw.locked"] == true {
            Source::UnavailableDrums("Unlock this drum clip before editing its steps.")
        } else if fields.get("org.rizzdaw.link").is_some() {
            Source::UnavailableDrums("Unlink this drum clip before editing its steps.")
        } else if editable() {
            Source::Drums
        } else {
            Source::UnavailableDrums("Unsupported drum recipe. Original clip preserved.")
        },
    )
}

fn instrument_button(s: &Studio, t: Tokens, status: forge_button::Status) -> El {
    if !matches!(
        status,
        forge_button::Status::NewTrack | forge_button::Status::Synth
    ) {
        return status.view(s, t);
    }
    let (label, help, open): (_, _, fn(&mut Studio, &mut rune::Tx)) = match source(s) {
        #[cfg(all(feature = "manifold-experimental", feature = "workspace-experimental"))]
        Source::Strings => (
            "Open Strings",
            "This track uses Strings. Open its editor or add Forge on a separate track.",
            crate::commands::open_strings,
        ),
        #[cfg(all(
            feature = "manifold-experimental",
            not(feature = "workspace-experimental")
        ))]
        Source::Strings => (
            "Strings · Notes",
            "Open the Strings part and choose Instrument for sound controls.",
            |s, tx| {
                crate::native_part::open_editor(s);
                tx.focus("part-tone", tx.focus_visible());
            },
        ),
        Source::Drums => (
            "Open Drums",
            "Open this clip’s Drum Rack. Add Forge on a separate track.",
            |s, tx| crate::commands::show(s, tx, crate::Page::Drums),
        ),
        Source::UnavailableDrums(reason) => {
            return button(
                t,
                "fx-forge",
                "Drum Rack · unavailable",
                status.width(),
                false,
                false,
                |_| {},
            )
            .help(reason);
        }
        Source::Synth => return status.view(s, t),
        _ => return forge_button::Status::NewTrack.view(s, t),
    };
    let selection = Selection::capture(s);
    button_tx(
        t,
        "fx-forge",
        label,
        status.width(),
        false,
        !s.automation.active(),
        move |s, tx| {
            if selection.current(s)
                && !s.fx.master
                && !s.automation.active()
                && !super::forge::editing(s)
            {
                open(s, tx);
                if crate::float::Panel::from_window_key(tx.window_key()).is_some() {
                    tx.focus_window("studio-main");
                }
            }
        },
    )
    .help(help)
    .press_on_return()
}

impl State {
    pub(super) fn select(&mut self, device: Option<DeviceId>) {
        self.device = device;
        self.folded = None;
        self.card_reveal = device;
        self.reveal = device;
        self.band = 0;
        self.eq = eq::State::default();
        self.key_menu = None;
    }

    /// Fresh state for another chain. The board's scroll mirror survives:
    /// the strip viewport is a retained element whose scroll offset persists
    /// across rebuilds, so dropping the mirror would desync drop targeting.
    fn switch_chain(&mut self, master: bool) {
        let scroll = self.board_scroll.clone();
        *self = State {
            master,
            board_scroll: scroll,
            ..Default::default()
        };
    }
}

pub(super) fn button(
    t: Tokens,
    key: impl Into<String>,
    name: &str,
    w: f32,
    selected: bool,
    enabled: bool,
    action: impl Fn(&mut Studio) + 'static,
) -> El {
    button_tx(t, key, name, w, selected, enabled, move |s, _| action(s))
}

fn button_tx(
    t: Tokens,
    key: impl Into<String>,
    name: &str,
    w: f32,
    selected: bool,
    enabled: bool,
    action: impl Fn(&mut Studio, &mut rune::Tx) + 'static,
) -> El {
    let key: String = key.into();
    let face = el()
        .key(key)
        .role("button")
        .label(name.to_owned())
        .size(w, 30.)
        .center()
        .radius(t.control_radius)
        .fill(if selected { t.accent } else { t.raised })
        .child(text(name.to_owned()).font(LABEL).color(if selected {
            t.background
        } else if enabled {
            t.text
        } else {
            t.secondary
        }));
    if !enabled {
        return face.disabled(true);
    }
    face.focusable(true)
        .focus_ring(2., 1., t.text)
        .hover_fill(if selected { t.text } else { t.stroke })
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            action(s, tx);
            tx.instant();
        })
}

fn key_badge_key(device: DeviceId) -> String {
    format!("fx-key-{device}")
}

fn key_strip(s: &Studio, target: DeviceTarget) -> Option<MixerStrip> {
    let DeviceTarget::Track(track) = target else {
        return None;
    };
    s.song
        .ctl
        .mixer_strips()
        .into_iter()
        .find(|strip| strip.track == track)
}

// Assignment only: device_key_peak returns source + level, without the
// compiled tap or a rolling transport receipt. A strip peak cannot fill in.
struct KeyAssignment<'a> {
    source: &'a str,
    tap: &'static str,
    detector: &'static str,
    external: Option<bool>,
}

fn key_assignment<'a>(
    s: &'a Studio,
    owner: rizz_core::TrackId,
    slot: &DeviceSlot,
) -> Option<KeyAssignment<'a>> {
    let doc = s.song.doc();
    let key = Patch::read(doc.track(owner)?)
        .ok()?
        .device_keys
        .into_iter()
        .find(|k| k.device == slot.id())?;
    let source = doc.track(key.source);
    let external = source.and_then(|_| s.song.ctl.external_key_setting(owner, slot.id()));
    let detector = match external {
        Some(false) => "Internal detector",
        Some(true) => "External detector",
        None if !slot.enabled() => "Bypassed",
        None if source.is_some()
            && matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Pump)) =>
        {
            "Key trigger"
        }
        None => "Detector unknown",
    };
    Some(KeyAssignment {
        source: source.map_or("Missing source", |track| track.name()),
        tap: match key.tap {
            Tap::PreFader => "Pre",
            Tap::PostFader => "Post",
        },
        detector,
        external,
    })
}

fn key_badge(
    colors: PedalColors,
    device: DeviceId,
    device_name: &str,
    assignment: Option<&KeyAssignment<'_>>,
    locked: bool,
    compact: bool,
) -> El {
    let assigned = assignment.is_some();
    let (w, h) = if compact { (49.0, 22.0) } else { (58.0, 25.0) };
    let jack_size = if compact { 11.0 } else { 13.0 };
    let center_size = jack_size * 0.42;
    let center_inset = (jack_size - center_size) / 2.0;
    let state = assignment.map_or_else(
        || "unassigned".to_owned(),
        |a| {
            format!(
                "assigned to {} · {} · {} · Level unavailable",
                a.source, a.tap, a.detector
            )
        },
    );
    let mut face = row()
        .key(key_badge_key(device))
        .role("button")
        .label(format!("{device_name} key input"))
        .a11y_value(state.clone())
        .size(w, h)
        .center()
        .center_y()
        .gap(4.0)
        .radius(6.0)
        .fill(Color::BLACK.alpha(if assigned { 0.34 } else { 0.24 }))
        .border(
            1.0,
            if assigned {
                colors.accent
            } else {
                colors.ink.alpha(0.30)
            },
        )
        .child(
            el().size(jack_size, jack_size)
                .radius(jack_size / 2.0)
                .fill(colors.metal.mix(Color::BLACK, 0.28))
                .border(0.8, Color::BLACK.alpha(0.58))
                .child(
                    el().size(center_size, center_size)
                        .radius(center_size / 2.0)
                        .absolute(center_inset, center_inset)
                        .fill(if assigned {
                            colors.accent
                        } else {
                            Color::BLACK.alpha(0.86)
                        }),
                ),
        )
        .child(text("KEY").font(COMPACT_CAPTION).color(if assigned {
            colors.accent
        } else {
            colors.ink
        }));
    if locked {
        return face
            .disabled(true)
            .help(format!("Key input is {state}. Frozen track is read only."));
    }
    face = face
        .focusable(true)
        .focus_ring(1.6, 0.8, colors.ink)
        .hover_border(colors.ink)
        .help(format!(
            "Key input is {state}. Click to choose a sidechain source track."
        ))
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            if s.fx.key_menu == Some(device) {
                s.fx.key_menu = None;
            } else {
                s.fx.board_menu = None;
                s.fx.key_menu = Some(device);
                tx.focus(format!("fx-key-popup-{device}"), true);
            }
            tx.instant();
        });
    face
}

fn close_key_menu(s: &mut Studio, tx: &mut rune::Tx, restore_focus: bool) {
    let device = s.fx.key_menu.take();
    if restore_focus && let Some(device) = device {
        tx.focus(key_badge_key(device), false);
    }
    tx.instant();
}

fn choose_key_source(
    s: &mut Studio,
    track: rizz_core::TrackId,
    device: DeviceId,
    source: Option<rizz_core::TrackId>,
    tx: &mut rune::Tx,
) {
    let intent = s
        .song
        .ctl
        .mixer_strips()
        .into_iter()
        .find(|strip| strip.track == track)
        .and_then(|strip| strip.intent(MixerAction::Key { device, source }));
    if let Some(intent) = intent {
        s.run(|c| c.apply_mixer_intent(intent));
    }
    s.fx.key_menu = None;
    tx.focus(key_badge_key(device), false);
    tx.instant();
}

struct KeyChoiceSpec {
    key: String,
    name: String,
    caption: String,
    selected: bool,
    size: [f32; 2],
    help: String,
}

fn key_choice(
    t: Tokens,
    spec: KeyChoiceSpec,
    action: impl Fn(&mut Studio, &mut rune::Tx) + 'static,
) -> El {
    let KeyChoiceSpec {
        key,
        name,
        caption,
        selected,
        size,
        help,
    } = spec;
    el().key(key)
        .role("button")
        .label(name)
        .size(size[0], size[1])
        .radius(4.0)
        .fill(if selected {
            t.accent.alpha(0.28)
        } else {
            Color::BLACK.alpha(0.0)
        })
        .border(
            1.0,
            if selected {
                t.accent
            } else {
                t.stroke.alpha(0.0)
            },
        )
        .child(
            text(caption)
                .font(CAPTION)
                .color(if selected { t.accent } else { t.text })
                .max_lines(1)
                .absolute(8.0, (size[1] - 12.0) / 2.0),
        )
        .focusable(true)
        .focus_ring(1.5, 0.5, t.text)
        .hover_fill(t.raised)
        .help(help)
        .press_on_return()
        .on_press(move |s: &mut Studio, tx: &mut rune::Tx| action(s, tx))
}

fn key_popup(
    s: &Studio,
    strip: &MixerStrip,
    slot: &DeviceSlot,
    device_name: &str,
    t: Tokens,
) -> El {
    let device = slot.id();
    let owner = strip.track;
    let assignment = key_assignment(s, owner, slot);
    let tap = assignment.as_ref().map_or("Post", |a| a.tap);
    let current = strip
        .keys
        .iter()
        .find_map(|(id, source)| (*id == device).then_some(*source))
        .flatten();
    let choices: Vec<_> = strip
        .sources
        .iter()
        .filter(|(id, _)| *id != strip.track)
        .cloned()
        .collect();
    let width = 258.0;
    let inner = width - 20.0;
    let row_h = 22.0;
    let row_step = 24.0;
    let list_content_h = if choices.is_empty() {
        row_h
    } else {
        choices.len() as f32 * row_step
    };
    let list_h = list_content_h.min(128.0);
    let list_y = 42.0;
    let disconnect_h = if current.is_some() { 29.0 } else { 0.0 };
    let height = list_y + list_h + disconnect_h + 9.0;
    let mut popup = el()
        .key(format!("fx-key-popup-{device}"))
        .role("dialog")
        .label(format!("{device_name} key source picker"))
        .focusable(true)
        .focus_ring(2.0, 1.0, t.text)
        .on_press(|_: &mut Studio, _: &mut rune::Tx| {})
        .on_escape(|s: &mut Studio, tx| close_key_menu(s, tx, true))
        .size(width, height)
        .fill(t.panel)
        .radius(7.0)
        .border(1.0, t.stroke)
        .clip_rounded(7.0)
        .shadow(8.0, 24.0, t.background.alpha(0.5))
        .anchored_fit(key_badge_key(device), Side::Bottom, Align::Start, 4.0)
        .anchored_margin(6.0)
        .child(
            text(format!("KEY  /  {device_name}"))
                .font(COMPACT_CAPTION)
                .color(t.secondary)
                .absolute(10.0, 9.0)
                .a11y_hidden(),
        )
        .child(
            text(assignment.as_ref().map_or_else(
                || "CONTROL INPUT · Post".to_owned(),
                |a| format!("{} · {} · Level unavailable", a.tap, a.detector),
            ))
            .font(COMPACT_CAPTION)
            .color(t.accent)
            .absolute(10.0, 24.0)
            .a11y_hidden(),
        );

    if choices.is_empty() {
        popup = popup.child(
            text("No source tracks")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(10.0, list_y + 5.0),
        );
    } else {
        let mut rows = el().key(format!("fx-key-sources-{device}"));
        for (row, (source, name)) in choices.iter().enumerate() {
            let source = *source;
            let selected = current == Some(source);
            rows = rows.child(
                key_choice(
                    t,
                    KeyChoiceSpec {
                        key: format!("fx-key-source-{device}-{source}"),
                        name: format!("Use {name} as the {device_name} key input"),
                        caption: name.clone(),
                        selected,
                        size: [inner, row_h],
                        help: format!(
                            "Assign {name} · {tap}-fader. This preserves the detector setting."
                        ),
                    },
                    move |s: &mut Studio, tx: &mut rune::Tx| {
                        choose_key_source(s, owner, device, Some(source), tx)
                    },
                )
                .absolute(0.0, row as f32 * row_step),
            );
        }
        popup = popup.child(
            el().key(format!("fx-key-source-scroll-{device}"))
                .size(inner, list_h)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(4.0)
                .child(rows.size(inner, list_content_h))
                .absolute(10.0, list_y),
        );
    }

    if current.is_some() {
        let external = assignment.and_then(|a| a.external);
        if let Some(external) = external {
            let revision = strip.revision;
            let session = s.session_id;
            let caption = if external {
                "Use internal detector"
            } else {
                "Use external detector"
            };
            popup = popup.child(
                key_choice(
                    t,
                    KeyChoiceSpec {
                        key: format!("fx-key-detector-{device}"),
                        name: format!("{caption} for {device_name}"),
                        caption: caption.to_owned(),
                        selected: false,
                        size: [inner - 88., 21.],
                        help: "Internal uses the main input. External uses the assigned source. Both keep the route.".to_owned(),
                    },
                    move |s, tx| {
                        if s.session_id == session
                            && s.fx.key_menu == Some(device)
                            && !s.fx.master
                            && let Some(track) = s.song.doc().tracks().get(s.track)
                            && track.id() == owner
                            && track.devices().iter()
                                .find(|d| Some(d.id()) == s.fx.device)
                                .or_else(|| track.devices().first())
                                .is_some_and(|selected| selected.id() == device)
                        {
                            s.run(|c| c.set_key_detector(revision, owner, device, !external));
                            close_key_menu(s, tx, true);
                        }
                    },
                )
                .absolute(98., list_y + list_h + 5.),
            );
        }
        popup = popup.child(
            key_choice(
                t,
                KeyChoiceSpec {
                    key: format!("fx-key-disconnect-{device}"),
                    name: format!("Disconnect the {device_name} key input"),
                    caption: "Disconnect".to_owned(),
                    selected: false,
                    size: [if external.is_some() { 84. } else { inner }, 21.0],
                    help: "Remove this sidechain assignment.".to_owned(),
                },
                move |s: &mut Studio, tx: &mut rune::Tx| {
                    choose_key_source(s, owner, device, None, tx)
                },
            )
            .absolute(10.0, list_y + list_h + 5.0),
        );
    }
    popup
}

fn key_overlay(s: &Studio, w: f32, h: f32, t: Tokens) -> El {
    let Some(device) = s.fx.key_menu else {
        return el();
    };
    if s.fx.master {
        return el();
    }
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return el();
    };
    let target = DeviceTarget::Track(track.id());
    let Some(strip) = key_strip(s, target) else {
        return el();
    };
    let Some(slot) = track.devices().iter().find(|slot| slot.id() == device) else {
        return el();
    };
    let DeviceKind::Builtin(kind) = slot.kind() else {
        return el();
    };
    if !strip.keys.iter().any(|(id, _)| *id == device) {
        return el();
    }
    let scrim = el()
        .key("fx-key-scrim")
        .role("none")
        .absolute(0.0, 0.0)
        .size(w, h)
        .hover_passes_below()
        .press_on_down()
        .on_press(|s: &mut Studio, tx: &mut rune::Tx| close_key_menu(s, tx, false))
        .on_wheel(|s: &mut Studio, _, tx| {
            close_key_menu(s, tx, false);
            true
        });
    el().key("fx-key-layer")
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(scrim)
        .child(key_popup(s, &strip, slot, kind.label(), t))
}

const LIBRARY: f32 = 286.;
const CARD_GUTTER: f32 = 10.;
const PARAM_PANEL_MIN: f32 = 310.; // plugins::device_panel's minimum width

fn compact_columns(w: f32, external_cards: bool) -> (f32, f32) {
    let board = ((w - LIBRARY - 52.) * 0.30).clamp(230., 330.);
    // Keep the board and drop targets stationary across selection and folding.
    let library = if external_cards && w - board - LIBRARY - 52. - CARD_GUTTER < PARAM_PANEL_MIN {
        156.
    } else {
        LIBRARY
    };
    (board, library)
}
const COMPACT_CAPTION: TextStyle = TextStyle::new(10.5, 450.0).lh(12.0);
const COMPACT_NUMBER: TextStyle = TextStyle::new(11.0, 550.0).mono().lh(12.0);

struct Rack<'a> {
    t: Tokens,
    target: DeviceTarget,
    slots: &'a [Arc<DeviceSlot>],
    index: usize,
    locked: bool,
    full_page: bool,
    compact: bool,
    forge: bool,
}

fn insert_name(slot: &DeviceSlot) -> &str {
    match slot.kind() {
        DeviceKind::Builtin(kind) => kind.label(),
        DeviceKind::Clap { plugin_name, .. } if !plugin_name.is_empty() => plugin_name,
        DeviceKind::Clap { .. } => "External",
    }
}

impl Rack<'_> {
    /// A fixed view of the inspected insert even when the board has scrolled
    /// away. Only the immediate neighbours are shown; their numbers distinguish
    /// repeated effects. The arrows and end labels never share a text box.
    fn flow(&self, slot: &DeviceSlot, w: f32, h: f32) -> El {
        let t = self.t;
        let i = self.index;
        let count = self.slots.len();
        let name = insert_name(slot);
        let (state, status, color) = match (slot.enabled(), slot.kind()) {
            (false, _) => ("bypassed", "OFF", t.warning),
            (true, DeviceKind::Clap { .. }) => {
                ("bypass off, check Plugins for activation", "EXT", t.text)
            }
            (true, DeviceKind::Builtin(_)) => ("enabled", "ON", t.text),
        };
        let label = format!(
            "Show {name} on the board, insert {} of {count}, {state}",
            i + 1
        );
        let id = slot.id();
        // Narrow summaries leave state to the board and inspector. Keep
        // ordinals for repeated names and the activation caveat for plugins.
        let stacked = w < 440. && h >= 28.;
        let side = if stacked {
            (w - 2. * 20. - 12.) / 3. + 20.
        } else {
            ((w - 200.) / 2.).clamp(46., 146.)
        };
        let middle = w - side * 2.;
        let text_width = side - 20.;
        let lines = |key: &'static str, j: usize, ink: Color| {
            let name = insert_name(&self.slots[j]);
            let mut cell = col().items_center();
            if j == i && matches!(slot.kind(), DeviceKind::Clap { .. }) {
                cell = cell.child(
                    text(format!("{:02} · {status}", j + 1))
                        .font(COMPACT_NUMBER)
                        .color(ink),
                );
            } else if self
                .slots
                .iter()
                .enumerate()
                .any(|(k, other)| k != j && insert_name(other) == name)
            {
                cell = cell.child(
                    text(format!("{:02}", j + 1))
                        .font(COMPACT_NUMBER)
                        .color(ink),
                );
            }
            cell.child(
                text(name.to_owned())
                    .key(key)
                    .font(CAPTION)
                    .color(ink)
                    .max_w(text_width)
                    .truncate()
                    .help_when_truncated(name.to_owned()),
            )
        };
        let neighbour = |key: &'static str, end: &str, index: Option<usize>| {
            let cell = el().size(text_width, h).center();
            let caption = match index.filter(|&j| j < count) {
                Some(j) if stacked => return cell.child(lines(key, j, t.secondary)),
                Some(j) if text_width >= 68. => {
                    format!("{:02} {}", j + 1, insert_name(&self.slots[j]))
                }
                Some(j) => format!("{:02}", j + 1),
                None => end.to_owned(),
            };
            cell.child(
                text(caption.clone())
                    .key(key)
                    .font(CAPTION)
                    .color(t.secondary)
                    .max_w(text_width)
                    .truncate()
                    .help_when_truncated(caption),
            )
        };
        let arrow = || {
            el().size(20., h)
                .center()
                .a11y_hidden()
                .child(text("→").font(LABEL).color(t.secondary))
        };
        let current = el()
            .key("fx-current")
            .role("button")
            .label(label.clone())
            .help(label)
            .size(middle, h)
            .center()
            .radius(t.control_radius)
            .fill(t.raised)
            .border(1., t.accent)
            .hover_border(t.text)
            .focusable(true)
            .focus_ring(2., 1., t.text)
            .press_on_return()
            .on_press(move |_: &mut Studio, tx: &mut rune::Tx| {
                let key = format!("board-node-{id}");
                tx.scroll_into_view_in("fx-board-strip", key.clone());
                tx.focus(key, true);
                tx.instant();
            })
            .child(if stacked {
                lines("fx-current-name", i, color).a11y_hidden()
            } else {
                text(format!("{:02}/{count:02}  ·  {status}  ·  {name}", i + 1))
                    .font(LABEL)
                    .color(color)
                    .max_w(middle - 12.)
                    .truncate()
                    .a11y_hidden()
            });
        row()
            .key("fx-flow")
            .size(w, h)
            .child(neighbour("fx-before", "In", i.checked_sub(1)))
            .child(arrow())
            .child(current)
            .child(arrow())
            .child(neighbour("fx-after", "Out", Some(i + 1)))
    }
}

/// Same selected slot and Forge priority as the mounted inspector. Only the
/// main poll reads the plugin, even for a native floating Devices window.
pub(super) fn external_selection(s: &Studio) -> Option<(DeviceTarget, &DeviceSlot, bool)> {
    if s.page != crate::Page::Devices
        && !s.bottom_tab_visible(crate::layout::BottomTab::Devices)
        && !crate::float::Panel::Devices.floated(s)
    {
        return None;
    }
    let separate = forge_button::in_compose(s);
    if !separate && super::forge::editing(s) {
        return None;
    }
    let doc = s.song.doc();
    let track = doc.tracks().get(s.track).filter(|_| !s.fx.master);
    let (owner, slots, locked) = match track {
        Some(t) => (
            DeviceTarget::Track(t.id()),
            t.devices(),
            rizz_engine::freeze::is_frozen(t),
        ),
        None => (DeviceTarget::Master, doc.master().devices(), false),
    };
    let slot = slots
        .iter()
        .find(|d| Some(d.id()) == s.fx.device)
        .or_else(|| slots.first())?;
    if (bottom_cards(s) && s.fx.folded == Some(slot.id()))
        || !matches!(slot.kind(), DeviceKind::Clap { .. })
        || (s.forge.open && forge_button::status(s, track, separate).available())
    {
        return None;
    }
    Some((owner, slot.as_ref(), locked))
}

fn bottom_cards(s: &Studio) -> bool {
    !s.fx.master
        && s.bottom_tab_visible(crate::layout::BottomTab::Devices)
        && !crate::float::Panel::Devices.floated(s)
}

impl Rack<'_> {
    fn details(&self, s: &Studio, w: f32, h: f32) -> El {
        if !bottom_cards(s)
            || self.forge
            || self.slots.is_empty()
            || self.target == DeviceTarget::Master
        {
            return self.inspector(s, w, h);
        }
        // Only the open card owns the live inspector (and its unique action keys).
        const HEAD: f32 = 30.;
        let width = (w - CARD_GUTTER).max(1.);
        // Budget for the shared inspector's title, optional key strip, pager
        // and three stacked parameter rows. The card list owns overflow;
        // never fetch or cache a second set of host values here.
        let min_body = if width >= PARAM_PANEL_MIN
            && matches!(self.slots[self.index].kind(), DeviceKind::Clap {instance, ..} if s.song.ctl.plugin_live(*instance))
        {
            34. + 34. + 2. + 40. + 3. * 68.
        } else {
            200.
        };
        let body = (h - HEAD - 34.).clamp(min_body, 440.);
        let mut stack = el();
        let mut y = 0.;
        for (i, slot) in self.slots.iter().enumerate() {
            let id = slot.id();
            let open = i == self.index && s.fx.folded != Some(id);
            let caption = format!(
                "{}  {:02}   {}   ·   {}",
                if open { "−" } else { "+" },
                i + 1,
                if !slot.enabled() {
                    "Bypassed"
                } else if matches!(slot.kind(), DeviceKind::Clap { .. }) {
                    "External"
                } else {
                    "On"
                },
                insert_name(slot)
            );
            let t = self.t;
            let header = el()
                .key(format!("fx-card-{id}"))
                .role("button")
                .label(caption.clone())
                .size(width, HEAD)
                .center()
                .radius(t.control_radius)
                .fill(if open { t.accent } else { t.raised })
                .hover_fill(if open { t.text } else { t.stroke })
                .focusable(true)
                .focus_ring(2., 1., t.text)
                .child(
                    text(caption.clone())
                        .font(LABEL)
                        .color(if open { t.background } else { t.text })
                        .max_w((width - 16.).max(1.))
                        .truncate()
                        .help_when_truncated(caption),
                )
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                    s.fx.select(Some(id));
                    if open {
                        s.fx.folded = Some(id);
                    }
                    tx.instant();
                })
                .press_on_return();
            let key = format!("fx-card-group-{id}");
            let height = HEAD + if open { body } else { 0. };
            let mut card = el()
                .key(key.clone())
                .size(width, height)
                .child(header.absolute(0., 0.));
            if open {
                card = card.child(self.inspector(s, width, body).absolute(0., HEAD));
            }
            // The board consumes its own reveal request, independently of this viewport.
            if s.fx.card_reveal == Some(id) {
                let reveal = if height <= h {
                    key
                } else {
                    format!("fx-card-{id}")
                };
                card = card.on_layout_tx(move |s: &mut Studio, _, tx: &mut rune::Tx| {
                    if s.fx.card_reveal == Some(id) {
                        s.fx.card_reveal = None;
                        tx.scroll_into_view_in("fx-card-list", reveal.clone());
                    }
                });
            }
            stack = stack.child(card.absolute(0., y));
            y += height + 4.;
        }
        el().key("fx-card-list")
            .size(w, h)
            .scroll(ScrollSpec::default())
            .child(stack.size(width, y))
    }
}

// Only the primary page can hand focus to the rack or its floating-window
// controls. Both the dock and the native host can mount in the background.
fn page_focus(panel: El, root: &'static str, target: &'static str) -> El {
    panel.on_mount(move |s: &mut Studio, tx| {
        if !crate::local_keyboard(s, tx)
            && !s.link.open
            && !s.menus.is_open()
            && s.tour.is_none()
            && !tx.focus_within(root)
        {
            tx.focus(target, true);
        }
    })
}

/// Check at the primary page boundary, before building any rack or Forge
/// controls. The floating host itself calls `view` with the same Studio.
pub(super) fn detached_page(s: &Studio, p: &crate::Palette, w: f32, h: f32) -> Option<El> {
    use crate::float::Panel;

    if s.page != crate::Page::Devices || !Panel::Devices.floated(s) {
        return None;
    }
    // Preserve the workspace's host generation checks and joined Mixer owner.
    #[cfg(feature = "workspace-experimental")]
    let page = crate::float::detached_page(s, p, w, h)?;
    #[cfg(not(feature = "workspace-experimental"))]
    let page = col()
        .size(w, h)
        .center()
        .gap(8.)
        .child(
            p.control("float-focus", "Focus floating Devices", 188., false, |_| {})
                .on_press(|s: &mut Studio, tx: &mut rune::Tx| {
                    if Panel::Devices.floated(s) && !s.project_path.active() {
                        crate::float::float(s, Panel::Devices, tx);
                    }
                }),
        )
        .child(
            p.control("page-redock", "Dock Devices", 188., false, |_| {})
                .disabled(!s.float_handles.contains_key(Panel::Devices.key()))
                .on_press(|s: &mut Studio, tx: &mut rune::Tx| {
                    if Panel::Devices.floated(s) && !s.project_path.active() {
                        crate::float::toggle_float(s, Panel::Devices, tx);
                    }
                }),
        );
    const ROOT: &str = "fx-detached-page";
    Some(page_focus(page.key(ROOT), ROOT, "float-focus"))
}

pub fn view(s: &Studio, w: f32, h: f32) -> El {
    // A bound editor uses the whole Devices surface, even if its track was
    // removed, so the draft can always be inspected and cancelled.
    let separate_forge = forge_button::in_compose(s);
    if !separate_forge && super::forge::editing(s) {
        return super::forge::view(s, w, h);
    }
    let t = match s.style {
        Style::Precision => Direction::Precision,
        Style::Instrument => Direction::Instrument,
        Style::Minimal => Direction::Technical,
    }
    .tokens();
    let doc = s.song.doc();
    let track = doc.tracks().get(s.track);
    let (target, slots, locked) = match track.filter(|_| !s.fx.master) {
        Some(track) => (
            DeviceTarget::Track(track.id()),
            track.devices(),
            rizz_engine::freeze::is_frozen(track),
        ),
        None => (DeviceTarget::Master, doc.master().devices(), false),
    };
    let index = slots
        .iter()
        .position(|d| Some(d.id()) == s.fx.device)
        .unwrap_or(0);
    let master = target == DeviceTarget::Master;
    let forge = forge_button::status(s, track.filter(|_| !master), separate_forge);
    let full_page = s.page == crate::Page::Devices && !crate::float::Panel::Devices.floated(s);
    let rack = Rack {
        t,
        target,
        slots,
        index,
        locked,
        full_page,
        compact: h < 480.0,
        forge: s.forge.open && forge.available(),
    };
    let instrument = track
        .filter(|_| !master)
        .and_then(|tr| rizzdaw_rune::controller::forge::instrument_name(tr));
    let title = if master {
        "Master output".to_owned()
    } else if let (Some(tr), Some(sound)) = (track, &instrument) {
        format!(
            "Track {:02}: {}    /    Instrument: Forge · {sound}",
            s.track + 1,
            tr.name()
        )
    } else {
        track
            .map(|tr| format!("{:02} · {}", s.track + 1, tr.name()))
            .unwrap_or_default()
    };
    // The bottom slot can clamp to about 150 pt total, leaving this view only
    // a little over 100 pt after the tab strip. In that extreme the chain
    // selector compresses into a short tool row instead of consuming half the
    // pedalboard's height.
    let tight = h < 170.0;
    let chrome_y = if tight { 6.0 } else { 12.0 };
    let control_h = if tight { 24.0 } else { 30.0 };
    let content_y = if tight { 40.0 } else { 54.0 };
    let bottom_pad = if tight { 6.0 } else { 12.0 };
    // Leave room for the disabled Forge reason even without hover. The
    // hint right-anchors inside a 520 pt reserve. The hint only
    // mounts when the title keeps at least a readable minimum beside it —
    // below that the overlap the old `.max(382.)` clamp produced is avoided
    // by dropping the hint, which is advisory text repeated in the board's
    // own empty state.
    let title_x = 370. + forge.width() + 10.;
    const HINT_W: f32 = 520.;
    let hint_x = w - HINT_W;
    // Preserve the frozen warning and the Forge editor's own identity. On a
    // populated chain use the advisory space for the actual processing order.
    let flow_w = (w - 14. - title_x - 96. - 12.).min(HINT_W);
    let current = slots
        .get(index)
        .filter(|_| !locked && !rack.forge && flow_w >= 284.);
    let show_hint = current.is_none()
        && !tight
        && (locked || instrument.is_none())
        && hint_x - title_x - 12.0 >= 120.0;
    let title_w = (if current.is_some() {
        w - 14. - flow_w - 12. - title_x
    } else if show_hint {
        hint_x - title_x - 12.0
    } else {
        w - 14.0 - title_x
    })
    .max(40.0);
    let mut panel = el()
        .key("fx-rack")
        .size(w, h)
        .fill(t.background)
        .child(
            button(t, "fx-track", "Track", 80., !master, track.is_some(), |s| {
                s.fx.switch_chain(false)
            })
            .h(control_h)
            .absolute(14., chrome_y),
        )
        .child(
            button(t, "fx-master", "Master", 80., master, true, |s| {
                s.fx.switch_chain(true)
            })
            .h(control_h)
            .absolute(100., chrome_y),
        )
        .child(
            instrument_button(s, t, forge)
                .h(control_h)
                .absolute(370., chrome_y),
        )
        .child(
            text(title.clone())
                .key("fx-title")
                .font(SECTION)
                .color(t.text)
                // The chrome row is absolutely positioned, so nothing stops
                // a long track name from running under the hint (or the
                // window edge) at narrow widths. Cap the title to whatever
                // the row actually leaves and elide past that; the full
                // name stays one hover away.
                .max_w(title_w)
                .truncate()
                .help_when_truncated(title)
                .absolute(title_x, chrome_y + 5.0),
        );
    if full_page {
        let chain = if master { "fx-master" } else { "fx-track" };
        panel = page_focus(panel, "fx-rack", chain);
    }
    for (key, name, x, dest) in [
        ("fx-prev-track", "‹ Track", 196., s.track.checked_sub(1)),
        ("fx-next-track", "Track ›", 284., s.track.checked_add(1)),
    ] {
        let dest = dest.filter(|i| *i < doc.tracks().len());
        panel = panel.child(
            button(t, key, name, 82., false, dest.is_some(), move |s| {
                if let Some(i) = dest
                    && i < s.song.doc().tracks().len()
                {
                    s.select_track(i);
                    s.fx.switch_chain(false);
                }
            })
            .h(control_h)
            .absolute(x, chrome_y),
        );
    }
    let hint = if locked {
        "Frozen track   /   read only"
    } else {
        "Drag pedals to reorder   ·   drag vertically for control   ·   Shift fine   ·   double-click resets"
    };
    let height = (h - content_y - bottom_pad).max(1.0);
    // Keep both the field and its filter local to the editable full page.
    // A shared window can still be rendering this same Studio after Zoom.
    let search = (full_page && !locked && height >= LIBRARY_HEADER + LIBRARY_ROW)
        .then_some(&s.fx.library_search);
    if search.is_some() {
        panel = panel.on_key_preview(|s: &mut Studio, ev, tx| {
            if ev.mods.is_empty()
                && matches!(&ev.key, rune::Key::Text(k) if k == "/")
                && !crate::local_keyboard(s, tx)
                && !s.menus.is_open()
                && !s.link.open
                && s.tour.is_none()
                && s.fx.board_menu.is_none()
                && s.fx.key_menu.is_none()
            {
                tx.focus(LIBRARY_SEARCH, true);
                return true;
            }
            false
        });
    }
    if let Some(slot) = current {
        panel = panel.child(
            rack.flow(slot, flow_w, control_h)
                .absolute(w - 14. - flow_w, chrome_y),
        );
    } else if show_hint {
        panel = panel.child(
            text(hint)
                .key("fx-hint")
                .font(CAPTION)
                .color(if locked { t.warning } else { t.secondary })
                // The hint lives in the full-width chrome row; LIBRARY only
                // bounds the lower inspector column, so do not use it as the
                // x origin. Reserve roughly the hint's own width instead.
                .absolute(hint_x, 20.),
        );
    }
    // The workspace strip stops growing its cards at 116 pt. On the built-in
    // page, align the chain with the editor so the library can use both rows.
    // Keep the dock, floating hosts, Forge and external inspectors independent.
    const BELOW_MIN: f32 = 240.;
    const GAP: f32 = 10.;
    let fit_strip = cfg!(feature = "workspace-experimental")
        && height >= 96. + GAP + BELOW_MIN
        && (full_page || (h < 620. && crate::float::Panel::Devices.floated(s)))
        && !rack.forge
        && slots
            .iter()
            .all(|d| matches!(d.kind(), DeviceKind::Builtin(_)));
    let (out, board_origin) = if h < 620. && !fit_strip {
        let external_cards = bottom_cards(s)
            && !master
            && !rack.forge
            && slots
                .iter()
                .any(|d| matches!(d.kind(), DeviceKind::Clap { .. }));
        let (board_w, library_w) = compact_columns(w, external_cards);
        (
            panel
                .child(
                    board::view(s, t, target, slots, locked, board_w, height)
                        .absolute(14., content_y),
                )
                .child(
                    rack.details(s, (w - board_w - library_w - 52.).max(1.), height)
                        .absolute(board_w + 26., content_y),
                )
                .child(
                    rack.library(height, library_w, search)
                        .absolute(w - library_w - 14., content_y),
                ),
            [14.0, content_y],
        )
    } else {
        let strip = if fit_strip {
            (height - GAP - BELOW_MIN).min(116.)
        } else {
            (height * 0.24).clamp(122., 168.)
        };
        let below_y = content_y + strip + GAP;
        let below_h = height - strip - GAP;
        let editor_w = (w - LIBRARY - 42.).max(1.);
        let side_library = fit_strip && full_page && editor_w >= 600.;
        let board_w = if side_library { editor_w } else { w - 28. };
        let (library_y, library_h) = if side_library {
            (content_y, height)
        } else {
            (below_y, below_h)
        };
        let rack = Rack {
            compact: rack.compact || (fit_strip && below_h < 480.),
            ..rack
        };
        (
            panel
                .child(
                    board::view(s, t, target, slots, locked, board_w, strip)
                        .absolute(14., content_y),
                )
                .child(rack.details(s, editor_w, below_h).absolute(14., below_y))
                .child(
                    rack.library(library_h, LIBRARY, search)
                        .absolute(w - LIBRARY - 14., library_y),
                ),
            [14.0, content_y],
        )
    };
    out.child(board::menu_overlay(s, t, board_origin, w, h, locked))
        .child(key_overlay(s, w, h, t))
}

#[derive(Clone, Copy)]
pub(super) struct PedalColors {
    pub(super) enclosure: Color,
    pub(super) edge: Color,
    pub(super) accent: Color,
    pub(super) ink: Color,
    pub(super) metal: Color,
}

impl PedalColors {
    fn light(self) -> Color {
        self.enclosure.mix(Color::WHITE, 0.035)
    }

    /// Text sits on a gradient. Check its lightest end, including when
    /// the effect is bypassed and the saved values are still useful.
    fn readout(self, active: bool) -> Color {
        let ink = if active { self.accent } else { self.ink };
        let minimum = 4.6 * (self.light().luminance() + 0.05) - 0.05;
        let start = ink.luminance();
        if start >= minimum {
            ink
        } else {
            ink.mix(Color::WHITE, ((minimum - start) / (1. - start)).min(1.))
        }
    }

    fn dark(self) -> Color {
        self.enclosure.mix(Color::BLACK, 0.38)
    }

    fn shadow(self) -> Color {
        self.enclosure.mix(Color::BLACK, 0.58)
    }
}

pub(super) fn pedal_colors(kind: BuiltinKind) -> PedalColors {
    let ink = Color::srgb(0xf4ead7);
    let metal = Color::srgb(0xa8adb0);
    let (enclosure, accent) = match kind {
        // Drive boxes: amber and deep orange-red.
        BuiltinKind::Saturation => (0x713716, 0xffc45f),
        BuiltinKind::Distortion => (0x752418, 0xff7a3d),
        // Modulation: teal, blue and violet are related but never identical.
        BuiltinKind::Chorus => (0x0f525b, 0x64eadb),
        BuiltinKind::Flanger => (0x1b3e73, 0x78b8ff),
        BuiltinKind::Phaser => (0x47326f, 0xc69aff),
        // Time-based effects: deep green and deep blue.
        BuiltinKind::Delay => (0x174a33, 0x75e39a),
        BuiltinKind::Reverb => (0x193c5d, 0x78c8ff),
        // Studio dynamics: related graphite and slate enclosures.
        BuiltinKind::Compressor => (0x2c343c, 0x9ed4ff),
        BuiltinKind::Limiter => (0x2e2a39, 0xffcf91),
        BuiltinKind::Gate => (0x24383b, 0x8ee0c4),
        BuiltinKind::DeEsser => (0x372f3e, 0xffa6c4),
        BuiltinKind::Multiband => (0x292f34, 0xb5c7ff),
        // Utility pedals: cream, nickel, silver and pale violet-grey.
        BuiltinKind::GainPan => (0x5c5543, 0xffdd8a),
        BuiltinKind::Equalizer => (0x4f5752, 0xc7e6bb),
        BuiltinKind::Filter => (0x46525a, 0x9ed4ff),
        BuiltinKind::Imager => (0x4c465a, 0xcfc4ff),
        // NL1 bass processors stay in the drive-adjacent orange/red/rust
        // family, split by hue and lightness so they do not read as copies
        // of Saturation or Distortion on the board.
        BuiltinKind::Squash => (0x7f4c17, 0xffb23f),
        BuiltinKind::Shaper => (0x641d36, 0xff5e8a),
        BuiltinKind::Crush => (0x4f2b1f, 0xff9270),
        // Auto Filter belongs with the slate filter hardware but carries a
        // cooler cyan accent than the static Filter pedal.
        BuiltinKind::AutoFilter => (0x2e5060, 0x65d6e7),
        // Pump and Transient are dynamics-adjacent graphite/olive hardware;
        // their pale readout accents separate them from Compressor and Gate.
        BuiltinKind::Pump => (0x24262b, 0xdbe4ef),
        BuiltinKind::Transient => (0x3d4034, 0xd7e39a),
        // Frequency Shifter and Formant sit beside the modulation family in
        // indigo and magenta-violet rather than Chorus teal, Flanger blue or
        // Phaser violet.
        BuiltinKind::FreqShift => (0x272d68, 0x8792ff),
        BuiltinKind::Formant => (0x5a2b60, 0xf09aff),
    };
    let enclosure = Color::srgb(enclosure);
    PedalColors {
        enclosure,
        edge: enclosure.mix(Color::BLACK, 0.48),
        accent: Color::srgb(accent),
        ink,
        metal,
    }
}

pub(super) fn light(c: Color, amount: f32) -> Color {
    c.mix(Color::WHITE, amount)
}

pub(super) fn dark(c: Color, amount: f32) -> Color {
    c.mix(Color::BLACK, amount)
}

fn arc_span_points(size: f32, inset: f32, start: f32, end: f32) -> Vec<[f32; 2]> {
    let start = start.clamp(0.0, 1.0);
    let end = end.clamp(start, 1.0);
    let span = end - start;
    let steps = ((48.0 * span).ceil() as usize).max(1);
    let radius = size / 2.0 - inset;
    let zero = 135f32.to_radians();
    let sweep = 270f32.to_radians();
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let value = start + span * i as f32 / steps as f32;
        let angle = zero + sweep * value;
        let (sin, cos) = angle.sin_cos();
        points.push([size / 2.0 + radius * cos, size / 2.0 + radius * sin]);
    }
    points
}

fn radial_arc_segment(
    size: f32,
    inset: f32,
    value: f32,
    inner: f32,
    outer: f32,
) -> ([f32; 2], [f32; 2]) {
    let centre = size / 2.0;
    let radius = size / 2.0 - inset;
    let angle = (135.0 + 270.0 * value.clamp(0.0, 1.0)).to_radians();
    let (sin, cos) = angle.sin_cos();
    (
        [
            centre + (radius - inner) * cos,
            centre + (radius - inner) * sin,
        ],
        [
            centre + (radius + outer) * cos,
            centre + (radius + outer) * sin,
        ],
    )
}

/// Outer M2 travel arc with radial end ticks and a pre-modulation base dot.
/// It is deliberately drawn in a slightly larger canvas overflowing the knob
/// face: the manual pointer, value arc and hit target remain unchanged, while
/// the control-voltage range reads as a separate outer control input rather
/// than another value track.
fn modulation_ring_shape(
    size: f32,
    [low, base, high]: [f32; 3],
    arc: Color,
    tick: Color,
    observed: Option<f32>,
) -> Shape {
    let stroke = (size * 0.035).clamp(1.6, 2.5);
    let inset = stroke / 2.0 + 0.9;
    let mut shape = Shape::new();
    if high - low > 0.001 {
        shape = shape.stroke_with(
            arc_span_points(size, inset, low, high),
            false,
            stroke,
            LineCap::Round,
            arc,
        );
    }
    for value in [low, high] {
        let (a, b) = radial_arc_segment(size, inset, value, 3.4, 1.3);
        shape = shape.segment(a, b, (stroke * 0.72).max(1.2), LineCap::Round, tick);
    }
    // The observed marker is the engine's last rendered pre-smoothing target
    // at the current base, drawn as a hollow pip distinct from the base dot.
    // It only arrives here when the playback engine has acknowledged the
    // pinned plan's generation; it is absent rather than stale otherwise.
    if let Some(position) = observed {
        let (a, b) = radial_arc_segment(size, inset, position.clamp(0.0, 1.0), 1.2, 2.6);
        shape = shape.segment(a, b, (stroke * 0.9).max(1.6), LineCap::Round, arc);
    }
    // Unlike the manual pointer this dot follows the render plan's applied
    // base, so automation can move it independently without making the manual
    // control appear to write itself.
    let (_, end) = radial_arc_segment(size, inset, base, 0.0, 1.0);
    let radius = (stroke * 0.82).max(1.8);
    shape.rounded_rect(
        [end[0] - radius, end[1] - radius, radius * 2.0, radius * 2.0],
        radius,
        tick,
    )
}

/// Speech for real normalized M2 travel. The control's ordinary value remains
/// its accessible value; the modulation base and possible range are appended
/// as a separate description rather than being folded into that value.
fn modulation_speech(desc: ParamDesc, [low, base, high]: [f32; 3]) -> String {
    let unit = |normalized| display(desc, desc.denormalize(normalized));
    format!(
        "Modulation base {}, range {} to {}",
        unit(base),
        unit(low),
        unit(high)
    )
}

fn find_desc(params: &'static [ParamDesc], key: &str) -> ParamDesc {
    params
        .iter()
        .copied()
        .find(|desc| desc.key == key)
        .unwrap_or(params[0])
}

fn knob_sizes(compact: bool) -> (f32, f32, f32) {
    if compact {
        // The bottom rack leaves roughly seventy-six logical pixels between
        // header and footer. A fifty-pixel hero plus compact label
        // and readout exactly fills that lane; smaller controls retain the
        // same hierarchy instead of clipping into the pedal chrome.
        (50.0, 38.0, 30.0)
    } else {
        // The tall Devices page has room for true performance controls. These
        // are deliberately much larger than the compact rack knobs: the hero
        // control is the thing a performer reaches for first, not one more
        // small screw in a sparse panel.
        (96.0, 60.0, 44.0)
    }
}

fn control_width(label: &str, readout: &str, minimum: f32) -> f32 {
    let chars = label.chars().count().max(readout.chars().count()) as f32;
    (chars * 7.0 + 12.0).max(minimum)
}

fn pointer_shape(size: f32, value: f32, color: Color) -> Shape {
    let centre = size / 2.0;
    let angle = (135.0 + 270.0 * value.clamp(0.0, 1.0)).to_radians();
    let (sin, cos) = angle.sin_cos();
    let inner = size * 0.135;
    let outer = size * 0.35;
    Shape::new().segment(
        [centre + inner * cos, centre + inner * sin],
        [centre + outer * cos, centre + outer * sin],
        (size * 0.036).clamp(1.8, 3.2),
        LineCap::Round,
        color,
    )
}

pub(super) fn knob_face(
    size: f32,
    normalized: f32,
    colors: PedalColors,
    enabled: bool,
    bipolar: bool,
    adjusting: bool,
    modulation: Option<([f32; 3], &str, Option<f32>)>,
) -> El {
    let track_color = Color::BLACK.alpha(if enabled { 0.42 } else { 0.25 });
    let arc_color = if adjusting {
        light(colors.accent, 0.32)
    } else if enabled {
        colors.accent
    } else {
        colors.accent.mix(Color::BLACK, 0.42)
    };
    let stroke_width = (size * 0.056).clamp(2.4, 5.);
    // Reserve the outer band inside the knob's hit bounds. A child extending
    // beyond those bounds can be clipped by a scrolling Forge viewport.
    let tick_space = (size * 0.08).max(3.);
    let inset = tick_space + if modulation.is_some() { 3.5 } else { 0. };
    let track = Shape::new().stroke_with(
        arc_span_points(size, inset, 0., 1.),
        false,
        stroke_width,
        LineCap::Round,
        track_color,
    );
    let mut value_shape = Shape::new();
    let origin: f32 = if bipolar { 0.5 } else { 0. };
    if normalized != origin {
        value_shape = value_shape.stroke_with(
            arc_span_points(size, inset, origin.min(normalized), origin.max(normalized)),
            false,
            stroke_width,
            LineCap::Round,
            arc_color,
        );
    }
    for tick in 0..=10 {
        let major = tick == 0 || tick == 10 || (bipolar && tick == 5);
        if !major && size < 58. {
            continue;
        }
        let length = if major {
            tick_space * 0.76
        } else {
            tick_space * 0.36
        };
        let (a, b) = radial_arc_segment(size, inset, tick as f32 / 10., 0., length);
        value_shape = value_shape.segment(
            a,
            b,
            if major { 1.6 } else { 1. },
            LineCap::Butt,
            colors.ink.alpha(if major && enabled { 0.9 } else { 0.38 }),
        );
    }
    let body_inset = (size * 0.156).max(5.5).max(inset + stroke_width * 0.65);
    let body = size - 2.0 * body_inset;
    let cap_inset = size * 0.418;
    let cap = size - 2.0 * cap_inset;
    let mut out = el()
        .size(size, size)
        .radius(size / 2.0)
        .fill(if adjusting {
            dark(colors.accent, 0.72)
        } else {
            colors.shadow()
        })
        .shadow(1.5, 4.0, Color::BLACK.alpha(0.32));
    if enabled {
        out = out.hover_fill(dark(colors.accent, 0.79));
    }
    if let Some((range, key, observed)) = modulation {
        let ring_arc = light(colors.accent, 0.28).alpha(if enabled { 0.92 } else { 0.42 });
        let ring_tick = colors.ink.alpha(if enabled { 0.88 } else { 0.38 });
        out = out.child(
            canvas(modulation_ring_shape(
                size, range, ring_arc, ring_tick, observed,
            ))
            .key(format!("fx-mod-ring-{key}"))
            .size(size, size)
            .absolute(0., 0.)
            .a11y_hidden(),
        );
    }
    out.child(canvas(track).size(size, size).absolute(0.0, 0.0))
        .child(canvas(value_shape).size(size, size).absolute(0.0, 0.0))
        .child(
            el().size(body, body)
                .absolute(body_inset, body_inset)
                .radius(body / 2.0)
                .fill(dark(colors.enclosure, 0.34))
                .gradient(light(colors.enclosure, 0.12), dark(colors.enclosure, 0.53))
                .border(
                    1.0,
                    if adjusting {
                        arc_color
                    } else {
                        colors.ink.alpha(0.22)
                    },
                ),
        )
        .child(
            canvas(pointer_shape(
                size,
                normalized,
                colors.ink.alpha(if enabled { 1. } else { 0.54 }),
            ))
            .size(size, size)
            .absolute(0.0, 0.0),
        )
        .child(
            el().size(cap, cap)
                .absolute(cap_inset, cap_inset)
                .radius(cap / 2.0)
                .fill(dark(colors.enclosure, 0.52))
                .border(1.0, Color::WHITE.alpha(0.08)),
        )
}

struct ParamDrag {
    start: Arc<Document>,
    device: DeviceId,
    key: &'static str,
    base: f32,
    motion: crate::precision::Drag,
}

pub(super) fn dragging_parameter(s: &Studio) -> bool {
    s.fx.param_drag.is_some()
}

struct ParamControl {
    target: DeviceTarget,
    device: DeviceId,
    desc: ParamDesc,
    value: f32,
    readout: String,
    modulation: Option<String>,
    readonly: bool,
    drag_travel: f32,
    draggable: bool,
}

fn wire_parameter_control(control: El, t: Tokens, spec: ParamControl) -> El {
    let ParamControl {
        target,
        device,
        desc,
        value,
        readout,
        modulation,
        readonly,
        drag_travel,
        draggable,
    } = spec;
    let key = desc.key;
    let boolean = desc.choices.len() == 2
        && desc.choices.first() == Some(&"off")
        && desc.choices.get(1) == Some(&"on");
    let focus_key = format!("fx-param-{key}");
    let owner = exact::Owner::new(target, device, desc);
    let mut control = control
        .key(focus_key.clone())
        .role(if boolean { "switch" } else { "slider" })
        .label(desc.name)
        .a11y_value(readout)
        .help(if boolean {
            format!(
                "{}. Press or use focused arrow keys to toggle. Double-click resets to {}.",
                desc.name,
                display(desc, desc.default)
            )
        } else {
            format!(
                "{}. Drag up or right to increase. Hold Shift for fine adjustment. Focus for arrows or wheel. Double-click resets to {}.",
                desc.name,
                display(desc, desc.default)
            )
        });
    if let Some(range) = modulation {
        // The base value remains the control's value; the configured swing is
        // a separate description, matching the view-model speech contract.
        control = control.append_control_description(range);
    }
    control = if boolean {
        control.checked(value >= 0.5)
    } else {
        control.range_value(value.into(), desc.min.into(), desc.max.into())
    };
    if readonly {
        return control.disabled(true);
    }
    let set = move |s: &mut Studio, v: f32| s.run(|c| c.set_builtin_param(target, device, key, v));
    control = control
        .focusable(true)
        .focus_ring(2., 1., t.text)
        .on_step(move |s: &mut Studio, delta, tx| {
            owner.finish(s, tx);
            let step = delta as f32;
            let next = if desc.is_discrete() {
                desc.clamp(value + step)
            } else {
                let travel = if tx.mods().shift { 1000. } else { 100. };
                desc.denormalize(desc.normalize(value) + step / travel)
            };
            set(s, next);
        })
        .on_step_limit(move |s: &mut Studio, end, tx| {
            owner.finish(s, tx);
            set(s, if end { desc.max } else { desc.min });
        })
        .on_set_value(move |s: &mut Studio, v, tx| {
            if v.is_finite() {
                owner.finish(s, tx);
                set(s, desc.clamp(v as f32));
            }
        })
        .on_double_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            owner.finish(s, tx);
            set(s, desc.default);
            tx.instant();
        })
        .on_focus_change(move |s: &mut Studio, focused, tx| {
            if focused && s.fx.overflow == Some(device) {
                tx.scroll_into_view_in("fx-saturation-scroll", format!("fx-knob-{key}"));
            }
            if !focused && s.fx.wheel.take_if(|w| w.owner == owner).is_some() {
                tx.instant();
            }
        })
        .on_wheel(move |s: &mut Studio, wheel, tx| {
            if wheel.cancelled {
                tx.instant();
                return s.fx.wheel.take_if(|w| w.owner == owner).is_some();
            }
            if tx.focused() != Some(focus_key.as_str()) || wheel.touch || dragging_parameter(s) {
                return false;
            }
            let ticks = crate::precision::wheel_ticks(
                wheel.mods,
                wheel.dx,
                wheel.unrouted_dy.unwrap_or(wheel.dy),
                wheel.ticks,
            )
            .filter(|_| !wheel.momentum);
            if let Some(ticks) = ticks {
                if desc.is_discrete() {
                    set(s, desc.clamp(value + ticks.signum()));
                    tx.instant();
                } else {
                    owner.turn(s, tx, ticks, wheel.mods.shift, value);
                }
            }
            let finished = wheel.phase == rune::GesturePhase::Ended && owner.finish(s, tx);
            finished || ticks.is_some() || s.fx.wheel.is_some()
        });
    if draggable {
        control = control.on_drag(move |s: &mut Studio, d, tx| {
            tx.instant();
            if d.phase == Phase::Down {
                owner.finish(s, tx);
                if dragging_parameter(s) || s.song.ctl.undo_stack().in_gesture() {
                    return;
                }
                let steps = (desc.max - desc.min).max(1.0);
                let travel = if desc.is_discrete() {
                    drag_travel.min(34.0 * steps)
                } else {
                    drag_travel
                };
                s.fx.param_drag = Some(ParamDrag {
                    start: s.song.doc().clone(),
                    device,
                    key,
                    base: value,
                    motion: crate::precision::Drag::new(
                        desc.normalize(value).into(),
                        travel.into(),
                    ),
                });
                s.song.ctl.begin_gesture(format!("Adjust {}", desc.name));
                return;
            }
            let Some(mut held) = s.fx.param_drag.take() else {
                return;
            };
            let previous = held.motion.position();
            let next = held.motion.pointer(d.dx, d.dy, tx.mods());
            if d.cancelled() || held.device != device || held.key != key || next.is_none() {
                s.run(|c| c.cancel_builtin_drag(&held.start, held.device, held.key));
                s.song.ctl.end_gesture();
                return;
            }
            // The callback can still hold the press frame's `value` when a
            // move and release both arrive before the next layout.
            let at_origin = held.motion.position() as f32 == desc.normalize(held.base);
            if d.phase == Phase::Up && at_origin {
                s.run(|c| c.cancel_builtin_drag(&held.start, held.device, held.key));
            } else if let Some(pos) = next.filter(|&p| p != previous) {
                let value = if at_origin {
                    held.base
                } else {
                    desc.denormalize(pos as f32)
                };
                set(s, value);
            }
            if d.phase == Phase::Up {
                s.song.ctl.end_gesture();
            } else {
                s.fx.param_drag = Some(held);
            }
        });
    }
    control
}

fn shifted_points(points: &[[f32; 2]], dx: f32, dy: f32) -> Vec<[f32; 2]> {
    points.iter().map(|[x, y]| [x + dx, y + dy]).collect()
}

/// Engraving is two passes: a dark cut just below the light ink line. Keeping
/// the effect alpha-low makes it read as texture in the enamel rather than as
/// another control layer competing with the knobs.
fn engraved(shape: Shape, points: Vec<[f32; 2]>, width: f32, color: Color) -> Shape {
    shape
        .stroke_with(
            shifted_points(&points, 0.0, 1.0),
            false,
            width + 0.7,
            LineCap::Round,
            Color::BLACK.alpha(0.16),
        )
        .stroke_with(points, false, width, LineCap::Round, color)
}

/// Large faint hardware engraving behind the tall-page controls. Each processor
/// family gets its own schematic mark, filling the broad enamel field without
/// adding fake metering or non-functional controls.
fn pedal_motif(kind: BuiltinKind, colors: PedalColors, pedal_w: f32, pedal_h: f32) -> El {
    let width = (pedal_w * 0.64).clamp(280.0, 500.0);
    let height = (pedal_h * 0.30).clamp(92.0, 150.0);
    let cx = width / 2.0;
    let cy = height / 2.0;
    let ink = colors.ink.alpha(0.13);
    let faint = colors.ink.alpha(0.085);
    let accent = colors.accent.alpha(0.17);
    let mut shape = Shape::new();
    match kind {
        BuiltinKind::GainPan | BuiltinKind::Imager => {
            shape = shape.line(
                [width * 0.10, height * 0.78],
                [width * 0.90, height * 0.78],
                1.0,
                LineCap::Round,
                faint,
            );
            for ring in 0..3 {
                let rx = width * (0.18 + 0.11 * ring as f32);
                let ry = height * (0.20 + 0.13 * ring as f32);
                let points = (0..=48)
                    .map(|i| {
                        let a = std::f32::consts::PI * i as f32 / 48.0;
                        [cx - rx * a.cos(), height * 0.78 - ry * a.sin()]
                    })
                    .collect();
                shape = engraved(shape, points, 1.25, faint);
            }
            shape = shape
                .segment(
                    [cx, height * 0.78],
                    [cx - width * 0.34, height * 0.34],
                    1.4,
                    LineCap::Round,
                    accent,
                )
                .segment(
                    [cx, height * 0.78],
                    [cx + width * 0.34, height * 0.34],
                    1.4,
                    LineCap::Round,
                    accent,
                );
        }
        BuiltinKind::Filter => {
            shape = shape.line(
                [width * 0.08, height * 0.78],
                [width * 0.92, height * 0.78],
                1.0,
                LineCap::Round,
                faint,
            );
            let cutoff = 0.58_f32;
            let points = (0..=80)
                .map(|i| {
                    let u = i as f32 / 80.0;
                    let resonance = 0.32 * (-((u - cutoff) * 9.0).powi(2)).exp();
                    let low_pass = if u <= cutoff {
                        1.0
                    } else {
                        1.0 / (1.0 + ((u - cutoff) / 0.22).powi(4))
                    };
                    let gain = (low_pass + resonance).min(1.25) / 1.25;
                    [
                        width * 0.08 + u * width * 0.84,
                        height * 0.78 - gain * height * 0.58,
                    ]
                })
                .collect();
            shape = engraved(shape, points, 1.8, accent);
        }
        BuiltinKind::Compressor | BuiltinKind::Limiter => {
            let knee = 0.56_f32;
            let knee_x = width * (0.10 + knee * 0.80);
            shape = shape
                .line(
                    [knee_x, height * 0.16],
                    [knee_x, height * 0.84],
                    0.9,
                    LineCap::Butt,
                    faint,
                )
                .line(
                    [width * 0.10, height * 0.84],
                    [width * 0.90, height * 0.84],
                    0.9,
                    LineCap::Butt,
                    faint,
                );
            let points = (0..=56)
                .map(|i| {
                    let u = i as f32 / 56.0;
                    let out = if u < knee {
                        u * 0.78
                    } else {
                        knee * 0.78 + (u - knee) * 0.34
                    };
                    [
                        width * 0.10 + u * width * 0.80,
                        height * 0.84 - out * height * 0.66,
                    ]
                })
                .collect();
            shape = engraved(shape, points, 1.8, accent);
        }
        BuiltinKind::Gate | BuiltinKind::DeEsser => {
            shape = shape.line(
                [width * 0.08, height * 0.76],
                [width * 0.92, height * 0.76],
                1.0,
                LineCap::Round,
                faint,
            );
            let points = vec![
                [width * 0.10, height * 0.76],
                [width * 0.22, height * 0.26],
                [width * 0.42, height * 0.34],
                [width * 0.62, height * 0.34],
                [width * 0.88, height * 0.76],
            ];
            shape = engraved(shape, points, 1.8, accent);
            for x in [0.28, 0.50, 0.72] {
                shape = shape.segment(
                    [width * x, height * 0.70],
                    [width * x, height * 0.82],
                    1.1,
                    LineCap::Round,
                    faint,
                );
            }
        }
        BuiltinKind::Delay => {
            shape = shape.line(
                [width * 0.08, cy],
                [width * 0.92, cy],
                1.0,
                LineCap::Round,
                faint,
            );
            for i in 0..7 {
                let u = i as f32;
                let x = width * (0.14 + u * 0.115);
                let amp = height * 0.34 * 0.72f32.powi(i);
                shape = shape.segment(
                    [x, cy - amp],
                    [x, cy + amp],
                    if i == 0 { 2.4 } else { 1.5 },
                    LineCap::Round,
                    if i == 0 { accent } else { ink },
                );
            }
        }
        BuiltinKind::Reverb => {
            shape = shape.line(
                [width * 0.08, cy],
                [width * 0.92, cy],
                1.0,
                LineCap::Round,
                faint,
            );
            for i in 0..26 {
                let u = i as f32 / 25.0;
                let randomish = ((i as f32 * 12.9898).sin() * 43_758.547).fract().abs();
                let decay = (1.0 - u).powf(1.45);
                let amp = height * (0.10 + 0.30 * randomish) * decay;
                let x = width * (0.10 + u * 0.80);
                shape = shape.segment(
                    [x, cy - amp],
                    [x, cy + amp],
                    1.25,
                    LineCap::Round,
                    if i < 3 { accent } else { ink },
                );
            }
        }
        BuiltinKind::Chorus | BuiltinKind::Flanger | BuiltinKind::Phaser => {
            for layer in 0..2 {
                let phase = layer as f32 * 0.9;
                let amplitude = height * if layer == 0 { 0.25 } else { 0.17 };
                let points = (0..=96)
                    .map(|i| {
                        let u = i as f32 / 96.0;
                        [
                            width * 0.08 + u * width * 0.84,
                            cy - (u * std::f32::consts::TAU * 2.0 + phase).sin() * amplitude,
                        ]
                    })
                    .collect();
                shape = engraved(
                    shape,
                    points,
                    if layer == 0 { 1.8 } else { 1.2 },
                    if layer == 0 { accent } else { faint },
                );
            }
        }
        BuiltinKind::Saturation | BuiltinKind::Distortion => {
            let mut clean = Vec::with_capacity(97);
            let mut driven = Vec::with_capacity(97);
            for i in 0..97 {
                let u = i as f32 / 96.0;
                let x = width * 0.08 + u * width * 0.84;
                let sine = (u * std::f32::consts::TAU * 2.0).sin();
                clean.push([x, cy - sine * height * 0.18]);
                let clipped = (sine * 1.9).clamp(-0.72, 0.72);
                driven.push([x, cy - clipped * height * 0.27]);
            }
            shape = engraved(shape, clean, 1.2, faint);
            shape = engraved(shape, driven, 2.0, accent);
        }
        BuiltinKind::Equalizer => {
            for row in 0..4 {
                let y = height * (0.28 + row as f32 * 0.15);
                shape = shape.line(
                    [width * 0.10, y],
                    [width * 0.90, y],
                    0.8,
                    LineCap::Butt,
                    faint,
                );
            }
            for band in 0..8 {
                let x = width * (0.13 + band as f32 * 0.105);
                shape = shape.segment(
                    [x, height * 0.24],
                    [x, height * 0.76],
                    if band == 3 { 2.0 } else { 1.0 },
                    LineCap::Round,
                    if band == 3 { accent } else { faint },
                );
            }
        }
        BuiltinKind::Multiband => {
            for x in [0.34, 0.62] {
                shape = shape.line(
                    [width * x, height * 0.16],
                    [width * x, height * 0.84],
                    1.0,
                    LineCap::Butt,
                    faint,
                );
            }
            let points = vec![
                [width * 0.10, height * 0.72],
                [width * 0.30, height * 0.38],
                [width * 0.48, height * 0.58],
                [width * 0.68, height * 0.30],
                [width * 0.90, height * 0.54],
            ];
            shape = engraved(shape, points, 1.8, accent);
        }
        BuiltinKind::Pump => {
            // Three repeating tempo ducking cycles: a sharp gain trough at the
            // boundary and an exponential-feeling recovery through each beat.
            shape = shape.line(
                [width * 0.08, height * 0.80],
                [width * 0.92, height * 0.80],
                0.9,
                LineCap::Butt,
                faint,
            );
            let points = (0..=144)
                .map(|i| {
                    let u = i as f32 / 144.0;
                    let phase = (u * 3.0).fract();
                    let recover = (phase / 0.78).clamp(0.0, 1.0);
                    let gain = 0.16 + 0.84 * recover.powf(0.58);
                    [
                        width * 0.08 + u * width * 0.84,
                        height * 0.80 - gain * height * 0.56,
                    ]
                })
                .collect();
            shape = engraved(shape, points, 1.9, accent);
            for beat in 0..=3 {
                let x = width * (0.08 + beat as f32 * 0.84 / 3.0);
                shape = shape.segment(
                    [x, height * 0.20],
                    [x, height * 0.84],
                    0.9,
                    LineCap::Butt,
                    faint,
                );
            }
        }
        BuiltinKind::Squash => {
            // Three band lanes with pairs of inward arrows: downward control
            // above the rail and upward lift below it.
            for lane in 0..3 {
                let y = height * (0.28 + lane as f32 * 0.22);
                shape = shape.line(
                    [width * 0.10, y],
                    [width * 0.90, y],
                    1.0,
                    LineCap::Round,
                    if lane == 1 { accent } else { faint },
                );
                for x in [0.30, 0.50, 0.70] {
                    let x = width * x;
                    shape = shape
                        .segment([x - 7.0, y - 12.0], [x, y], 1.2, LineCap::Round, ink)
                        .segment([x + 7.0, y - 12.0], [x, y], 1.2, LineCap::Round, ink)
                        .segment([x - 7.0, y + 12.0], [x, y], 1.2, LineCap::Round, ink)
                        .segment([x + 7.0, y + 12.0], [x, y], 1.2, LineCap::Round, ink);
                }
            }
            for x in [0.38, 0.64] {
                shape = shape.line(
                    [width * x, height * 0.16],
                    [width * x, height * 0.84],
                    0.9,
                    LineCap::Butt,
                    faint,
                );
            }
        }
        BuiltinKind::Shaper => {
            // Input sine and its folded/clipped output transfer shape.
            let mut clean = Vec::with_capacity(97);
            let mut shaped = Vec::with_capacity(97);
            for i in 0..97 {
                let u = i as f32 / 96.0;
                let x = width * 0.08 + u * width * 0.84;
                let sine = (u * std::f32::consts::TAU * 2.0).sin();
                clean.push([x, cy - sine * height * 0.17]);
                let folded = (std::f32::consts::FRAC_PI_2 * sine * 1.7).sin() * 0.82;
                shaped.push([x, cy - folded * height * 0.28]);
            }
            shape = engraved(shape, clean, 1.1, faint);
            shape = engraved(shape, shaped, 1.9, accent);
        }
        BuiltinKind::Crush => {
            // Quantised staircase over a bit-reduced sample-and-hold rail.
            shape = shape.line(
                [width * 0.08, cy],
                [width * 0.92, cy],
                0.9,
                LineCap::Butt,
                faint,
            );
            let mut points = Vec::with_capacity(40);
            for step in 0..16 {
                let x0 = width * (0.10 + step as f32 * 0.80 / 16.0);
                let x1 = width * (0.10 + (step + 1) as f32 * 0.80 / 16.0);
                let level = cy + ((step % 5) as f32 - 2.0) * height * 0.085;
                points.push([x0, level]);
                points.push([x1, level]);
            }
            shape = engraved(shape, points, 1.9, accent);
            for bit in 0..5 {
                let y = cy + (bit as f32 - 2.0) * height * 0.085;
                shape = shape.line(
                    [width * 0.10, y],
                    [width * 0.90, y],
                    0.65,
                    LineCap::Butt,
                    faint,
                );
            }
        }
        BuiltinKind::AutoFilter => {
            // Resonant low-pass response with a pair of swept cutoff ghosts.
            for (pass, color) in [(0.0, accent), (-0.09, faint), (0.09, faint)] {
                let cutoff = 0.54 + pass;
                let points = (0..=80)
                    .map(|i| {
                        let u = i as f32 / 80.0;
                        let resonance = 0.30 * (-((u - cutoff) * 10.0).powi(2)).exp();
                        let low_pass = if u <= cutoff {
                            1.0
                        } else {
                            1.0 / (1.0 + ((u - cutoff) / 0.20).powi(4))
                        };
                        let gain = (low_pass + resonance).min(1.25) / 1.25;
                        [
                            width * 0.08 + u * width * 0.84,
                            height * 0.78 - gain * height * 0.56,
                        ]
                    })
                    .collect();
                shape = engraved(shape, points, if pass == 0.0 { 1.9 } else { 1.1 }, color);
            }
            shape = shape.segment(
                [width * 0.45, height * 0.18],
                [width * 0.62, height * 0.18],
                1.5,
                LineCap::Round,
                accent,
            );
        }
        BuiltinKind::FreqShift => {
            // Two detuned sideband waves: same amplitude, slightly different
            // cycle counts, crossing at the carrier nulls.
            for layer in 0..2 {
                let cycles = if layer == 0 { 2.0 } else { 2.35 };
                let points = (0..=112)
                    .map(|i| {
                        let u = i as f32 / 112.0;
                        [
                            width * 0.08 + u * width * 0.84,
                            cy - (u * std::f32::consts::TAU * cycles).sin() * height * 0.24,
                        ]
                    })
                    .collect();
                shape = engraved(
                    shape,
                    points,
                    if layer == 0 { 1.8 } else { 1.2 },
                    if layer == 0 { accent } else { faint },
                );
            }
        }
        BuiltinKind::Transient => {
            // Drum-hit envelope: fast attack spike, shaped sustain tail, and a
            // faint steady-state reference line.
            shape = shape.line(
                [width * 0.08, height * 0.62],
                [width * 0.92, height * 0.62],
                0.9,
                LineCap::Butt,
                faint,
            );
            let points = vec![
                [width * 0.10, height * 0.78],
                [width * 0.20, height * 0.16],
                [width * 0.29, height * 0.34],
                [width * 0.52, height * 0.58],
                [width * 0.90, height * 0.76],
            ];
            shape = engraved(shape, points, 2.0, accent);
            shape = shape
                .segment(
                    [width * 0.20, height * 0.16],
                    [width * 0.20, height * 0.80],
                    0.9,
                    LineCap::Butt,
                    faint,
                )
                .segment(
                    [width * 0.52, height * 0.58],
                    [width * 0.52, height * 0.80],
                    0.9,
                    LineCap::Butt,
                    faint,
                );
        }
        BuiltinKind::Formant => {
            // Two vowel formant peaks per band, morphing wider apart toward
            // the right like a vowel/comb resonance schematic.
            shape = shape.line(
                [width * 0.08, height * 0.78],
                [width * 0.92, height * 0.78],
                0.9,
                LineCap::Butt,
                faint,
            );
            for formant in 0..2 {
                let center = 0.32 + formant as f32 * 0.26;
                let points = (0..=64)
                    .map(|i| {
                        let u = i as f32 / 64.0;
                        let width_factor = 0.030 + formant as f32 * 0.012;
                        let peak = (-((u - center) / width_factor).powi(2)).exp();
                        let second =
                            0.45 * (-((u - center - 0.12) / (width_factor * 1.5)).powi(2)).exp();
                        [
                            width * 0.08 + u * width * 0.84,
                            height * 0.78 - (peak + second).min(1.0) * height * 0.54,
                        ]
                    })
                    .collect();
                shape = engraved(
                    shape,
                    points,
                    if formant == 0 { 1.9 } else { 1.2 },
                    if formant == 0 { accent } else { faint },
                );
            }
        }
    }
    canvas(shape)
        .size(width, height)
        .absolute((pedal_w - width) / 2.0, (pedal_h - height) / 2.0 + 4.0)
        .a11y_hidden()
}

pub(super) fn screw(x: f32, y: f32, colors: PedalColors) -> El {
    el().size(8.0, 8.0)
        .absolute(x, y)
        .radius(4.0)
        .fill(dark(colors.metal, 0.20))
        .gradient(light(colors.metal, 0.25), dark(colors.metal, 0.45))
        .border(0.8, Color::BLACK.alpha(0.50))
}

impl Rack<'_> {
    fn bypass_switch(&self, slot: &DeviceSlot, colors: PedalColors, compact: bool) -> El {
        let t = self.t;
        let target = self.target;
        let device = slot.id();
        let name = insert_name(slot);
        let active = slot.enabled();
        let (state, fill, ink) = if active {
            ("Active", colors.accent, t.background)
        } else {
            ("Bypassed", t.background, t.warning)
        };
        let switch = row()
            .key("fx-bypass")
            .role("switch")
            .label(format!("{name} enabled, insert {}", self.index + 1))
            .a11y_value(state)
            .checked(active)
            .size(110., if compact { 28. } else { 32. })
            .center()
            .center_y()
            .gap(7.)
            .radius(t.control_radius)
            .fill(fill)
            .border(1., if active { colors.edge } else { t.warning })
            .child(
                el().size(24., 14.)
                    .radius(7.)
                    .fill(ink)
                    .a11y_hidden()
                    .child(
                        el().size(10., 10.)
                            .radius(5.)
                            .fill(fill)
                            .absolute(if active { 12. } else { 2. }, 2.),
                    ),
            )
            .child(
                el().size(64., 16.)
                    .center()
                    .a11y_hidden()
                    .child(text(state).key("fx-bypass-state").font(LABEL).color(ink)),
            );
        if self.locked {
            return switch.disabled(true).help("Frozen track is read only.");
        }
        switch
            .focusable(true)
            .focus_ring(2., 1., t.text)
            .hover_border(colors.ink)
            .press_scale(0.97)
            .press_on_return()
            .help(if active {
                format!("Bypass {name}")
            } else {
                format!("Enable {name}")
            })
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                s.run(|c| c.set_builtin_enabled(target, device, !active));
                tx.instant();
            })
    }
}

const LIBRARY_SCROLL: &str = "fx-card-library";
const LIBRARY_SEARCH: &str = "fx-library-search";
const LIBRARY_HEADER: f32 = 41.;
const LIBRARY_ROW: f32 = 38.;

// Measure the unfiltered catalogue so typing never moves the first result
// or changes the scrollport. Keep four points for focus on each tile edge.
fn library_rows(available: f32, rows: usize) -> (f32, f32) {
    let visible = (available / LIBRARY_ROW).floor().min(rows as f32);
    if visible < 1. {
        return (LIBRARY_ROW, available);
    }
    let pitch = (available / visible).floor().min(56.);
    (pitch, pitch * visible)
}

/// Studio previews Escape before the focused text input gets a turn.
pub(crate) fn library_escape(s: &mut Studio, tx: &mut rune::Tx) -> bool {
    if s.page != crate::Page::Devices
        || crate::float::Panel::Devices.floated(s)
        || !tx.focus_within("fx-library")
    {
        return false;
    }
    if !s.fx.library_search.text.is_empty() {
        s.fx.library_search = rune::TextEdit::default();
        tx.scroll_to_y(LIBRARY_SCROLL, 0.);
        tx.focus(LIBRARY_SEARCH, true);
    } else if tx.focused() == Some(LIBRARY_SEARCH) {
        let master = s.fx.master || s.song.doc().tracks().get(s.track).is_none();
        tx.focus(if master { "fx-master" } else { "fx-track" }, true);
    } else {
        return false;
    }
    tx.instant();
    true
}

fn library_kinds(query: &str) -> impl Iterator<Item = BuiltinKind> + use<> {
    let query = query.trim().to_ascii_lowercase();
    rizz_dsp::available_builtins().filter(move |kind| {
        let id = kind.type_str().trim_start_matches("builtin.");
        query.is_empty()
            || id.contains(&query)
            || kind.label().to_ascii_lowercase().contains(&query)
    })
}

fn library_tile_key(kind: BuiltinKind) -> String {
    format!("fx-add-{}", kind.type_str().trim_start_matches("builtin."))
}

fn library_key(
    i: usize,
    columns: usize,
    search: Option<&str>,
    event: &rune::KeyEvent,
    tx: &mut rune::Tx,
) -> bool {
    use rune::Key;
    if !event.mods.is_empty() {
        return false;
    }
    // Follow the filtered menu order. Leave Tab and Shift+Tab to Rune so
    // either edge of the grid can hand focus back to the surrounding Studio.
    let mut kinds = library_kinds(search.unwrap_or_default());
    let next = match event.key {
        Key::Home => kinds.next(),
        Key::End => kinds.last(),
        Key::Up if i < columns && search.is_some() => {
            tx.focus(LIBRARY_SEARCH, true);
            return true;
        }
        Key::Up => i.checked_sub(columns).and_then(|j| kinds.nth(j)),
        Key::Down => kinds.nth(i + columns),
        Key::Left | Key::Right if columns == 1 => return false,
        Key::Left if !i.is_multiple_of(columns) => kinds.nth(i - 1),
        Key::Right if i % columns + 1 < columns => kinds.nth(i + 1),
        Key::Left | Key::Right => None,
        _ => return false,
    };
    if let Some(kind) = next {
        tx.focus(library_tile_key(kind), true);
    }
    true
}

fn append_builtin(
    s: &mut Studio,
    tx: &mut rune::Tx,
    target: DeviceTarget,
    index: usize,
    kind: BuiltinKind,
) {
    if tx.key_repeat() {
        return;
    }
    let mut added = None;
    s.run(|c| {
        added = Some(c.insert_builtin(target, index, kind)?);
        Ok(())
    });
    if added.is_some() {
        s.fx.select(added);
        if tx.focus_visible() || tx.focused() == Some(LIBRARY_SEARCH) {
            let key = library_tile_key(kind);
            tx.focus(key.clone(), true);
            tx.scroll_into_view_in(LIBRARY_SCROLL, key);
        }
    }
}

impl Rack<'_> {
    fn search_field(&self, edit: &rune::TextEdit) -> El {
        let t = self.t;
        let target = self.target;
        let index = self.slots.len();
        rune::text_input(edit, LABEL)
            .key(LIBRARY_SEARCH)
            .label("Search built-in effects")
            .help("Press / to search. Down browses matches. Enter adds the first match. Esc clears, then returns to the chain.")
            .single_line()
            .max_len(80)
            .placeholder("Search effects (/)", t.secondary)
            .size(128., 28.)
            .padding(6.)
            .color(t.text)
            .fill(t.background)
            .border(1., t.stroke)
            .radius(t.control_radius)
            .focus_ring(2., 1., t.accent)
            .caret_color(t.accent)
            .on_edit(|s: &mut Studio| &mut s.fx.library_search)
            .on_input_change(|_: &mut Studio, tx| {
                tx.scroll_to_y(LIBRARY_SCROLL, 0.);
                tx.instant();
            })
            .on_input_key(move |s: &mut Studio, ev, tx| {
                use rune::Key;
                if !ev.mods.is_empty() || !matches!(ev.key, Key::Down | Key::Enter) {
                    return false;
                }
                let query = s.fx.library_search.text.trim();
                if let Some(kind) = library_kinds(query).next() {
                    if ev.key == Key::Enter && !query.is_empty() {
                        append_builtin(s, tx, target, index, kind);
                    } else {
                        tx.focus(library_tile_key(kind), true);
                    }
                    tx.instant();
                }
                true
            })
    }

    fn library(&self, h: f32, width: f32, search: Option<&rune::TextEdit>) -> El {
        let t = self.t;
        let target = self.target;
        let index = self.slots.len();
        let columns = if width < LIBRARY { 1 } else { 2 };
        // Keep the heading stationary unless the bottom dock is so short
        // that it would leave less than one complete row for the scrollport.
        let header = if h >= LIBRARY_HEADER + LIBRARY_ROW {
            LIBRARY_HEADER
        } else {
            0.
        };
        let searchable = search.is_some();
        let query = search.map_or("", |edit| edit.text.as_str());
        let (pitch, viewport) = if self.full_page {
            let rows = rizz_dsp::available_builtins().count().div_ceil(columns);
            library_rows(h - header, rows)
        } else {
            (LIBRARY_ROW, h - header)
        };
        let mut grid = el();
        let mut bottom = 0.;
        for (i, kind) in library_kinds(query).enumerate() {
            let mut add = button_tx(
                t,
                library_tile_key(kind),
                kind.label(),
                128.,
                false,
                !self.locked,
                move |s, tx| append_builtin(s, tx, target, index, kind),
            )
            .label(format!(
                "Add {}  ·  click or Enter appends, drag onto the board inserts",
                kind.label()
            ));
            // Click appends at the end; dragging the same tile onto the board
            // inserts at the gap under the pointer.
            if !self.locked {
                add = add
                    .drag_payload(board::LibraryDrag { kind })
                    .press_on_return()
                    .on_key(move |s: &mut Studio, event, tx| {
                        let query = searchable.then_some(s.fx.library_search.text.as_str());
                        library_key(i, columns, query, event, tx)
                    })
                    .on_focus_change(move |_: &mut Studio, focused, tx| {
                        if focused && tx.focus_visible() {
                            tx.scroll_into_view_in(LIBRARY_SCROLL, library_tile_key(kind));
                        }
                    });
            }
            let y = (i / columns) as f32 * pitch;
            bottom = y + pitch;
            grid = grid.child(
                add.h(pitch - 8.)
                    .absolute(12. + (i % columns) as f32 * 134., y + 4.),
            );
        }
        let empty = bottom == 0.;
        if empty {
            bottom = LIBRARY_ROW;
            grid = grid.child(
                text("No matching effects")
                    .key("fx-library-empty")
                    .font(LABEL)
                    .color(t.secondary)
                    .absolute(12., 8.),
            );
        }
        // The first insert can add fx-flow ahead of this panel. Keep the
        // scrollport and its focused tile attached across that sibling shift.
        let mut library = el()
            .key("fx-library")
            .size(width, h)
            .fill(t.panel)
            .radius(t.panel_radius);
        if header > 0. {
            library = library.child(if let Some(edit) = search {
                self.search_field(edit).absolute(12., 7.)
            } else {
                text("ADD TO CHAIN")
                    .font(LABEL)
                    .color(t.secondary)
                    .absolute(14., 15.)
            });
            if columns == 2 && !self.locked && (searchable || bottom > viewport) {
                let hint = if empty {
                    "Esc clears search"
                } else if !query.trim().is_empty() {
                    "Enter adds · Esc clears"
                } else if searchable && bottom > viewport {
                    "Scroll ↕ · Enter adds"
                } else if bottom > viewport {
                    "Scroll ↕  ·  Enter to add"
                } else {
                    "↓ browse · Enter adds"
                };
                library = library.child(
                    text(hint)
                        .key("fx-library-scroll-hint")
                        .font(CAPTION)
                        .color(t.secondary)
                        .absolute(if searchable { 148. } else { 138. }, 16.),
                );
            }
        }
        library.child(
            el().key(LIBRARY_SCROLL)
                .size(width, viewport)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(4.)
                .child(grid.size(width, bottom))
                .absolute(0., header),
        )
    }

    fn param_unknown(&self, s: &Studio, device: DeviceId, key: &str) -> bool {
        s.song
            .ctl
            .extensions()
            .params
            .get(&device)
            .is_some_and(|raw| raw.contains_key(key))
    }

    fn knob(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        desc: ParamDesc,
        label: &str,
        size: f32,
        colors: PedalColors,
    ) -> El {
        let key = desc.key;
        let device = slot.id();
        let unknown = self.param_unknown(s, device, key);
        let stored = desc.clamp(slot.params().get(key).unwrap_or(desc.default));
        let value = exact::preview(s, device, desc, stored);
        let normalized = desc.normalize(value);
        let mut readout = display(desc, value);
        if unknown {
            readout = "read only".into();
        }
        let enabled = slot.enabled() && !unknown;
        // The pinned render plan is the only source of range truth. It already
        // excludes disabled/missing devices, invalid/discrete destinations,
        // external processors and targets with no real M2 binding, and its
        // base reflects automation when a lane is driving the parameter.
        let range = enabled
            .then(|| s.song.ctl.builtin_modulation_range(device, key))
            .flatten()
            .filter(|&[low, base, high]| {
                !desc.is_discrete() && 0.0 <= low && low <= base && base <= high && high <= 1.0
            });
        let observed = (enabled && s.playing)
            .then(|| s.song.ctl.builtin_modulation_observed(device, key))
            .flatten();
        let adjusting = stored != value
            || s.fx
                .param_drag
                .as_ref()
                .is_some_and(|d| d.device == device && d.key == key);
        let face = knob_face(
            size,
            normalized,
            colors,
            enabled && !self.locked,
            desc.min < 0. && desc.min == -desc.max,
            adjusting,
            range.map(|range| (range, key, observed)),
        );
        let face = wire_parameter_control(
            face,
            self.t,
            ParamControl {
                target: self.target,
                device,
                desc,
                value,
                readout: readout.clone(),
                modulation: range.map(|range| modulation_speech(desc, range)),
                readonly: self.locked || unknown,
                drag_travel: if desc.is_discrete() {
                    145.
                } else {
                    crate::precision::ROTARY as f32
                },
                draggable: true,
            },
        );
        let width = control_width(label, &readout, size + 34.);
        let owner = exact::Owner::new(self.target, device, desc);
        let editable = !self.locked && !unknown && !desc.is_discrete();
        let face = if editable {
            face.on_key_preview(move |s: &mut Studio, event, tx| {
                if event.key == rune::Key::Enter && event.mods.is_empty() {
                    owner.begin(s, tx);
                    return true;
                }
                if event.mods != rune::Mods::SHIFT {
                    return false;
                }
                let delta = match event.key {
                    rune::Key::Up | rune::Key::Right => 0.001,
                    rune::Key::Down | rune::Key::Left => -0.001,
                    _ => return false,
                };
                owner.finish(s, tx);
                let next = desc.denormalize(normalized + delta);
                owner.set(s, next);
                tx.instant();
                true
            })
        } else {
            face
        };
        let number = text(readout)
            .font(if self.compact { COMPACT_NUMBER } else { NUMBER })
            .color(colors.readout(enabled))
            .max_lines(1);
        let number = if editable {
            owner.readout(s, self.t, number, width, self.compact)
        } else {
            number
        };
        col()
            .key(format!("fx-knob-{key}"))
            .w(width)
            .center()
            .gap(if self.compact { 1.0 } else { 2.0 })
            .child(face)
            .child(
                text(label.to_owned())
                    .font(if self.compact {
                        COMPACT_CAPTION
                    } else {
                        CAPTION
                    })
                    .color(if unknown { self.t.warning } else { colors.ink })
                    .max_lines(1),
            )
            .child(number)
    }

    fn toggle(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        desc: ParamDesc,
        label: &str,
        colors: PedalColors,
    ) -> El {
        let key = desc.key;
        let device = slot.id();
        let unknown = self.param_unknown(s, device, key);
        let value = desc.clamp(slot.params().get(key).unwrap_or(desc.default));
        let on = value >= 0.5;
        let readonly = self.locked || unknown;
        let (toggle_w, toggle_h) = if self.compact {
            (28.0, 34.0)
        } else {
            (32.0, 42.0)
        };
        let (cap_w, cap_h) = if self.compact {
            (15.0, 12.0)
        } else {
            (18.0, 15.0)
        };
        let face = el()
            .size(toggle_w, toggle_h)
            .radius(7.0)
            .fill(Color::BLACK.alpha(0.30))
            .border(1.0, colors.edge)
            .child(
                el().size(cap_w, cap_h)
                    .radius(4.0)
                    .fill(if on {
                        light(colors.metal, 0.16)
                    } else {
                        dark(colors.metal, 0.20)
                    })
                    .gradient(light(colors.metal, 0.26), dark(colors.metal, 0.44))
                    .border(0.8, Color::BLACK.alpha(0.50))
                    .shadow(1.0, 3.0, Color::BLACK.alpha(0.35))
                    .absolute(
                        (toggle_w - cap_w) / 2.0,
                        if on { 3.0 } else { toggle_h - cap_h - 3.0 },
                    ),
            );
        let mut face = wire_parameter_control(
            face,
            self.t,
            ParamControl {
                target: self.target,
                device,
                desc,
                value,
                readout: display(desc, value),
                modulation: None,
                readonly,
                drag_travel: 34.0,
                draggable: false,
            },
        );
        if !readonly {
            let target = self.target;
            face = face.on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                s.run(|c| c.set_builtin_param(target, device, key, if on { 0.0 } else { 1.0 }));
                tx.instant();
            });
        }
        col()
            .key(format!("fx-toggle-{key}"))
            .w(control_width(label, if on { "On" } else { "Off" }, 54.0))
            .center()
            .gap(if self.compact { 1.0 } else { 2.0 })
            .child(face)
            .child(
                text(label.to_owned())
                    .font(if self.compact {
                        COMPACT_CAPTION
                    } else {
                        CAPTION
                    })
                    .color(if unknown { self.t.warning } else { colors.ink })
                    .max_lines(1),
            )
            .child(
                text(if on { "On" } else { "Off" })
                    .font(if self.compact { COMPACT_NUMBER } else { NUMBER })
                    .color(colors.readout(on && slot.enabled() && !unknown)),
            )
    }

    /// Hardware-style stepped selector for a short enum parameter. The whole
    /// strip is the parameter control for wheel, keyboard, fine editing and
    /// double-click reset; the individual enamel buttons are direct-choice
    /// shortcuts. This keeps one stable `fx-param-*` key while giving rate and
    /// mode choices the feel of a real selector rail instead of a data-grid knob.
    fn choice_strip(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        desc: ParamDesc,
        label: &str,
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let key = desc.key;
        let device = slot.id();
        let unknown = self.param_unknown(s, device, key);
        let value = desc.clamp(slot.params().get(key).unwrap_or(desc.default));
        let selected = value.round() as usize;
        let readonly = self.locked || unknown;
        let target = self.target;
        let mut strip = row().center_y().gap(if compact { 5.0 } else { 6.0 });
        for (i, choice) in desc.choices.iter().enumerate() {
            let active = i == selected;
            let caption = match (key, *choice) {
                ("curve", "quarter") => "1/4".to_owned(),
                ("curve", "eighth") => "1/8".to_owned(),
                ("curve", "half") => "1/2".to_owned(),
                ("key", "internal") if compact => "INT".to_owned(),
                ("key", "external") if compact => "EXT".to_owned(),
                (_, "frequency") => "FREQ".to_owned(),
                ("mode", "low_pass") => "LP".to_owned(),
                ("mode", "band_pass") => "BP".to_owned(),
                ("mode", "high_pass") => "HP".to_owned(),
                ("mode", "notch") => "NCH".to_owned(),
                ("mode", "formant") => "FMT".to_owned(),
                (_, "asymmetric") => "ASYM".to_owned(),
                (_, "rectify_full") => "FULL".to_owned(),
                (_, "rectify_half") => "HALF".to_owned(),
                _ => choice.replace('_', " ").to_uppercase(),
            };
            let width = if caption == "CUSTOM" {
                if compact { 58. } else { 68. }
            } else {
                (caption.chars().count() as f32 * if compact { 5.3 } else { 6.0 }
                    + if compact { 11.0 } else { 14.0 })
                .clamp(
                    if compact { 25.0 } else { 31.0 },
                    if compact { 48.0 } else { 62.0 },
                )
            };
            let mut face = el()
                .key(format!("fx-choice-{key}-{i}"))
                .role("button")
                .label(format!("{} {choice}", desc.name))
                .checked(active)
                .size(width, if compact { 20.0 } else { 25.0 })
                .center()
                .radius(if compact { 5.0 } else { 7.0 })
                .fill(if active {
                    colors.accent
                } else {
                    Color::BLACK.alpha(if compact { 0.40 } else { 0.30 })
                })
                .border(
                    1.0,
                    if active {
                        colors.ink
                    } else {
                        colors.ink.alpha(0.22)
                    },
                )
                .child(
                    text(caption)
                        .font(if compact { COMPACT_CAPTION } else { CAPTION })
                        .color(if active {
                            Color::BLACK.alpha(0.84)
                        } else if unknown {
                            self.t.warning
                        } else {
                            colors.ink
                        }),
                );
            face = if readonly {
                face.disabled(true)
            } else {
                face.focusable(true)
                    .focus_ring(1.5, 0.5, colors.ink)
                    .hover_border(colors.ink)
                    .help(format!(
                        "Select {} for {}. Double-click the selector rail to reset to {}.",
                        choice.replace('_', " "),
                        desc.name,
                        display(desc, desc.default)
                    ))
                    .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                        s.run(|c| c.set_builtin_param(target, device, key, i as f32));
                        tx.instant();
                    })
            };
            strip = strip.child(face);
        }
        let readout = if unknown {
            "read only".to_owned()
        } else {
            display(desc, value)
        };
        let wired = wire_parameter_control(
            strip,
            self.t,
            ParamControl {
                target,
                device,
                desc,
                value,
                readout: readout.clone(),
                modulation: None,
                readonly,
                drag_travel: 34.0,
                draggable: false,
            },
        );
        col()
            .key(format!("fx-choice-strip-{key}"))
            .center()
            .gap(if compact { 1.0 } else { 2.0 })
            .child(wired)
            .child(
                text(label.to_owned())
                    .font(if compact { COMPACT_CAPTION } else { CAPTION })
                    .color(if unknown { self.t.warning } else { colors.ink })
                    .max_lines(1),
            )
            .child(
                text(readout)
                    .font(if compact { COMPACT_NUMBER } else { NUMBER })
                    .color(colors.readout(slot.enabled() && !unknown))
                    .max_lines(1),
            )
    }

    /// Dense vertical control used by Pump's sixteen-point curve editor. It is
    /// deliberately small visually, but it is the same accessible parameter
    /// control as a full knob: drag, wheel, focus keys, Shift-fine and reset
    /// all come from `wire_parameter_control`.
    fn micro_slider(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        desc: ParamDesc,
        label: &str,
        colors: PedalColors,
        bipolar: bool,
    ) -> El {
        let key = desc.key;
        let device = slot.id();
        let unknown = self.param_unknown(s, device, key);
        let stored = desc.clamp(slot.params().get(key).unwrap_or(desc.default));
        let value = exact::preview(s, device, desc, stored);
        let normalized = desc.normalize(value);
        let enabled = slot.enabled() && !unknown;
        let height = 56.0;
        let thumb_y = 3.0 + (1.0 - normalized) * (height - 10.0);
        let mut face = el()
            .size(17.0, height)
            .radius(5.0)
            .fill(Color::BLACK.alpha(0.27))
            .border(0.8, colors.edge)
            .child(
                el().size(3.0, height - 8.0)
                    .absolute(7.0, 4.0)
                    .radius(1.5)
                    .fill(colors.ink.alpha(if enabled { 0.18 } else { 0.09 })),
            );
        if bipolar {
            face = face.child(
                el().size(11.0, 1.0)
                    .absolute(3.0, height * 0.5)
                    .fill(colors.ink.alpha(0.22)),
            );
        }
        face = face.child(
            el().size(15.0, 4.0)
                .absolute(1.0, thumb_y)
                .radius(2.0)
                .fill(if enabled {
                    colors.accent
                } else {
                    colors.accent.mix(Color::BLACK, 0.45)
                })
                .shadow(0.5, 2.0, Color::BLACK.alpha(0.35)),
        );
        let readout = if unknown {
            "read only".to_owned()
        } else {
            display(desc, value)
        };
        let wired = wire_parameter_control(
            face,
            self.t,
            ParamControl {
                target: self.target,
                device,
                desc,
                value,
                readout,
                modulation: None,
                readonly: self.locked || unknown,
                drag_travel: 92.0,
                draggable: true,
            },
        );
        col()
            .key(format!("fx-micro-{key}"))
            .w(29.0)
            .center()
            .gap(1.0)
            .child(wired)
            .child(
                text(label.to_owned())
                    .font(CAPTION)
                    .color(if unknown { self.t.warning } else { colors.ink })
                    .max_lines(1),
            )
    }

    fn control_row(&self, controls: Vec<El>, compact: bool) -> El {
        let mut out = row()
            .flex_wrap()
            .justify_center()
            .center_y()
            .gap(if compact { 5.0 } else { 9.0 });
        for control in controls {
            out = out.child(control);
        }
        out
    }

    fn centered_sections(&self, sections: Vec<El>, compact: bool) -> El {
        self.centered_sections_gap(sections, compact, 11.0)
    }

    fn centered_sections_gap(&self, sections: Vec<El>, compact: bool, gap: f32) -> El {
        let mut out = col()
            .items_center()
            .justify_center()
            .gap(if compact { 5.0 } else { gap });
        for section in sections {
            out = out.child(section);
        }
        out
    }

    fn band_selector(
        &self,
        prefix: &str,
        labels: &[&str],
        selected: usize,
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let mut out = row().center_y().gap(if compact { 3.0 } else { 5.0 });
        for (i, label) in labels.iter().enumerate() {
            let active = i == selected;
            let width = if compact { 30.0 } else { 42.0 };
            let face = el()
                .key(format!("{prefix}-{i}"))
                .role("button")
                .label(format!("Select {label} band"))
                .checked(active)
                .size(width, if compact { 23.0 } else { 27.0 })
                .center()
                .radius(7.0)
                .fill(if active {
                    colors.accent
                } else {
                    Color::BLACK.alpha(0.22)
                })
                .border(1.0, if active { colors.ink } else { colors.edge })
                .child(text((*label).to_owned()).font(CAPTION).color(if active {
                    Color::BLACK.alpha(0.82)
                } else {
                    colors.ink
                }))
                .focusable(true)
                .focus_ring(2., 1., colors.ink)
                .hover_border(colors.ink)
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                    s.fx.band = i;
                    tx.instant();
                });
            out = out.child(face);
        }
        out
    }

    /// Utility pedal: two large performance knobs with the phase and mono
    /// utilities moved to a small hardware-toggle row.
    fn gain_pan_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, _, _) = knob_sizes(compact);
        let gain = self.knob(s, slot, find_desc(params, "gain_db"), "Gain", hero, colors);
        let pan = self.knob(s, slot, find_desc(params, "pan"), "Pan", hero, colors);
        let toggles = vec![
            self.toggle(
                s,
                slot,
                find_desc(params, "phase_invert_l"),
                "Inv L",
                colors,
            ),
            self.toggle(
                s,
                slot,
                find_desc(params, "phase_invert_r"),
                "Inv R",
                colors,
            ),
            self.toggle(s, slot, find_desc(params, "mono"), "Mono", colors),
        ];
        if compact {
            let mut controls = vec![gain, pan];
            controls.extend(toggles);
            self.control_row(controls, compact)
        } else {
            self.centered_sections_gap(
                vec![
                    self.control_row(vec![gain, pan], compact),
                    self.control_row(toggles, compact),
                ],
                compact,
                44.0,
            )
        }
    }

    /// Filter pedal: frequency owns the centre, with mode/slope as small
    /// stepped controls and resonance/gain as the supporting pair.
    fn filter_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let mode = self.knob(s, slot, find_desc(params, "mode"), "Mode", small, colors);
        let freq = self.knob(s, slot, find_desc(params, "freq_hz"), "Freq", hero, colors);
        let q = self.knob(
            s,
            slot,
            find_desc(params, "q"),
            "Resonance",
            standard,
            colors,
        );
        let gain = self.knob(
            s,
            slot,
            find_desc(params, "gain_db"),
            "Gain",
            standard,
            colors,
        );
        let slope = self.knob(s, slot, find_desc(params, "slope"), "Slope", small, colors);
        if compact {
            self.control_row(vec![mode, freq, q, gain, slope], compact)
        } else {
            self.centered_sections(
                vec![
                    self.control_row(vec![mode, slope], compact),
                    freq,
                    self.control_row(vec![q, gain], compact),
                ],
                compact,
            )
        }
    }

    /// Limiter pedal: the two safety controls are large and balanced, release
    /// is the smaller timing control underneath.
    fn limiter_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, _) = knob_sizes(compact);
        let drive = self.knob(
            s,
            slot,
            find_desc(params, "drive_db"),
            "Drive",
            hero,
            colors,
        );
        let ceiling = self.knob(
            s,
            slot,
            find_desc(params, "ceiling_db"),
            "FX ceiling",
            hero,
            colors,
        ).help("Applies at this insert. Later effects and fader gain can exceed the ceiling. Check the post-fader master peak.");
        let release = self.knob(
            s,
            slot,
            find_desc(params, "release_ms"),
            "Release",
            standard,
            colors,
        );
        if compact {
            self.control_row(vec![drive, ceiling, release], compact)
        } else {
            self.centered_sections_gap(
                vec![self.control_row(vec![drive, ceiling], compact), release],
                compact,
                44.0,
            )
        }
    }

    /// Stereo utility pedal: width dominates, balance and mono-bass are the
    /// correction pair beneath it.
    fn imager_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, _) = knob_sizes(compact);
        let width = self.knob(s, slot, find_desc(params, "width"), "Width", hero, colors);
        let balance = self.knob(
            s,
            slot,
            find_desc(params, "balance"),
            "Balance",
            standard,
            colors,
        );
        let mono = self.knob(
            s,
            slot,
            find_desc(params, "mono_bass_hz"),
            "Mono bass",
            standard,
            colors,
        );
        if compact {
            self.control_row(vec![width, balance, mono], compact)
        } else {
            self.centered_sections_gap(
                vec![width, self.control_row(vec![balance, mono], compact)],
                compact,
                44.0,
            )
        }
    }

    /// Studio compressor: the signal-flow controls form one continuous row,
    /// while detector and knee are the smaller shaping controls below.
    fn compressor_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let detector = self.knob(
            s,
            slot,
            find_desc(params, "detector"),
            "Detector",
            small,
            colors,
        );
        let threshold = self.knob(
            s,
            slot,
            find_desc(params, "threshold_db"),
            "Threshold",
            hero,
            colors,
        );
        let ratio = self.knob(
            s,
            slot,
            find_desc(params, "ratio"),
            "Ratio",
            standard,
            colors,
        );
        let knee = self.knob(s, slot, find_desc(params, "knee_db"), "Knee", small, colors);
        let attack = self.knob(
            s,
            slot,
            find_desc(params, "attack_ms"),
            "Attack",
            standard,
            colors,
        );
        let release = self.knob(
            s,
            slot,
            find_desc(params, "release_ms"),
            "Release",
            standard,
            colors,
        );
        let makeup = self.knob(
            s,
            slot,
            find_desc(params, "makeup_db"),
            "Makeup",
            standard,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", small, colors);
        if compact {
            self.control_row(
                vec![
                    threshold, ratio, attack, release, makeup, mix, knee, detector,
                ],
                compact,
            )
        } else {
            self.centered_sections_gap(
                vec![
                    self.control_row(
                        vec![threshold, ratio, attack, release, makeup, mix],
                        compact,
                    ),
                    self.control_row(vec![detector, knee], compact),
                ],
                compact,
                28.0,
            )
        }
    }

    /// Gate pedal: threshold is the hero; the time controls form a clear
    /// left-to-right envelope row and the safety controls sit underneath.
    fn gate_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let threshold = self.knob(
            s,
            slot,
            find_desc(params, "threshold_db"),
            "Threshold",
            hero,
            colors,
        );
        let attack = self.knob(
            s,
            slot,
            find_desc(params, "attack_ms"),
            "Attack",
            standard,
            colors,
        );
        let hold = self.knob(
            s,
            slot,
            find_desc(params, "hold_ms"),
            "Hold",
            standard,
            colors,
        );
        let release = self.knob(
            s,
            slot,
            find_desc(params, "release_ms"),
            "Release",
            standard,
            colors,
        );
        let range = self.knob(
            s,
            slot,
            find_desc(params, "range_db"),
            "Range",
            standard,
            colors,
        );
        let hysteresis = self.knob(
            s,
            slot,
            find_desc(params, "hysteresis_db"),
            "Hysteresis",
            small,
            colors,
        );
        if compact {
            self.control_row(
                vec![threshold, attack, hold, release, range, hysteresis],
                compact,
            )
        } else {
            self.centered_sections(
                vec![
                    threshold,
                    self.control_row(vec![attack, hold, release], compact),
                    self.control_row(vec![range, hysteresis], compact),
                ],
                compact,
            )
        }
    }

    /// De-esser pedal: frequency and threshold are the two large targeting
    /// controls; listen is a hardware switch rather than another knob.
    fn deesser_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let freq = self.knob(
            s,
            slot,
            find_desc(params, "freq_hz"),
            "Frequency",
            hero,
            colors,
        );
        let threshold = self.knob(
            s,
            slot,
            find_desc(params, "threshold_db"),
            "Threshold",
            hero,
            colors,
        );
        let range = self.knob(
            s,
            slot,
            find_desc(params, "range_db"),
            "Range",
            standard,
            colors,
        );
        let attack = self.knob(
            s,
            slot,
            find_desc(params, "attack_ms"),
            "Attack",
            small,
            colors,
        );
        let release = self.knob(
            s,
            slot,
            find_desc(params, "release_ms"),
            "Release",
            small,
            colors,
        );
        let listen = self.toggle(s, slot, find_desc(params, "listen"), "Listen", colors);
        if compact {
            self.control_row(
                vec![freq, threshold, range, attack, release, listen],
                compact,
            )
        } else {
            self.centered_sections(
                vec![
                    self.control_row(vec![freq, threshold], compact),
                    range,
                    self.control_row(vec![attack, release, listen], compact),
                ],
                compact,
            )
        }
    }

    /// Delay pedal: sync controls form the top rank; time, feedback and mix
    /// are the performance row; colour/filter controls sit at the bottom.
    fn delay_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let sync = self.toggle(s, slot, find_desc(params, "sync"), "Sync", colors);
        let division = self.knob(
            s,
            slot,
            find_desc(params, "division"),
            "Division",
            small,
            colors,
        );
        let time = self.knob(s, slot, find_desc(params, "time_ms"), "Time", hero, colors);
        let feedback = self.knob(
            s,
            slot,
            find_desc(params, "feedback"),
            "Feedback",
            hero,
            colors,
        );
        let ping = self.toggle(s, slot, find_desc(params, "ping_pong"), "Ping pong", colors);
        let filter = self.knob(
            s,
            slot,
            find_desc(params, "filter_hz"),
            "Low pass",
            standard,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", standard, colors);
        let tempo = self.knob(s, slot, find_desc(params, "bpm"), "Tempo", small, colors);
        if compact {
            self.control_row(
                vec![sync, division, time, feedback, mix, ping, filter, tempo],
                compact,
            )
        } else {
            self.centered_sections(
                vec![
                    self.control_row(vec![sync, division, tempo], compact),
                    self.control_row(vec![time, feedback, mix], compact),
                    self.control_row(vec![ping, filter], compact),
                ],
                compact,
            )
        }
    }

    /// Reverb pedal: decay dominates, size is its partner, and the remaining
    /// spatial controls form a balanced lower row.
    fn reverb_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let mode = self.knob(s, slot, find_desc(params, "mode"), "Mode", small, colors);
        let predelay = self.knob(
            s,
            slot,
            find_desc(params, "predelay_ms"),
            "Pre-delay",
            small,
            colors,
        );
        let decay = self.knob(
            s,
            slot,
            find_desc(params, "decay_ms"),
            "Decay",
            hero,
            colors,
        );
        let size = self.knob(s, slot, find_desc(params, "size"), "Size", standard, colors);
        let damping = self.knob(
            s,
            slot,
            find_desc(params, "damping"),
            "Damping",
            standard,
            colors,
        );
        let width = self.knob(
            s,
            slot,
            find_desc(params, "width"),
            "Width",
            standard,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", standard, colors);
        if compact {
            self.control_row(
                vec![mode, predelay, decay, size, damping, width, mix],
                compact,
            )
        } else {
            self.centered_sections(
                vec![
                    self.control_row(vec![mode, predelay], compact),
                    self.control_row(vec![decay, size], compact),
                    self.control_row(vec![damping, width, mix], compact),
                ],
                compact,
            )
        }
    }

    /// Modulation pedals all make rate and depth the twin heroes, then arrange
    /// their family-specific colour controls in distinct lower ranks.
    fn modulation_layout(
        &self,
        kind: BuiltinKind,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let rate = self.knob(s, slot, find_desc(params, "rate_hz"), "Rate", hero, colors);
        let depth = self.knob(s, slot, find_desc(params, "depth"), "Depth", hero, colors);
        let delay = self.knob(
            s,
            slot,
            find_desc(params, "delay_ms"),
            "Delay",
            small,
            colors,
        );
        let feedback = self.knob(
            s,
            slot,
            find_desc(params, "feedback"),
            "Feedback",
            standard,
            colors,
        );
        let stereo = self.knob(
            s,
            slot,
            find_desc(params, "stereo"),
            "Stereo",
            small,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", standard, colors);
        if compact {
            let mut controls = vec![rate, depth];
            if kind == BuiltinKind::Phaser {
                controls.push(self.knob(
                    s,
                    slot,
                    find_desc(params, "center_hz"),
                    "Center",
                    standard,
                    colors,
                ));
            } else {
                controls.push(delay);
            }
            controls.extend([feedback, stereo, mix]);
            return self.control_row(controls, compact);
        }
        match kind {
            BuiltinKind::Chorus => self.centered_sections(
                vec![
                    self.control_row(vec![rate, depth], compact),
                    self.control_row(vec![delay, feedback, stereo], compact),
                    mix,
                ],
                compact,
            ),
            BuiltinKind::Flanger => self.centered_sections_gap(
                vec![
                    self.control_row(vec![rate, depth, feedback], compact),
                    self.control_row(vec![delay, stereo, mix], compact),
                ],
                compact,
                26.0,
            ),
            _ => {
                let center = self.knob(
                    s,
                    slot,
                    find_desc(params, "center_hz"),
                    "Center",
                    standard,
                    colors,
                );
                self.centered_sections(
                    vec![
                        self.control_row(vec![rate, depth], compact),
                        self.control_row(vec![center, feedback], compact),
                        self.control_row(vec![stereo, mix], compact),
                    ],
                    compact,
                )
            }
        }
    }

    /// Eight-band EQ: a numbered band selector chooses one band at a time,
    /// keeping the pedal usable in both the compact strip and the tall page.
    /// Frequency, gain and Q are the three large controls for that band.
    fn equalizer_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, _, small) = knob_sizes(compact);
        let selected = s.fx.band.min(7);
        let base = selected * 6;
        let enabled = self.toggle(s, slot, params[base], "On", colors);
        let mode = self.knob(s, slot, params[base + 1], "Type", small, colors);
        let freq = self.knob(s, slot, params[base + 2], "Freq", hero, colors);
        let gain = self.knob(s, slot, params[base + 3], "Gain", hero, colors);
        let q = self.knob(s, slot, params[base + 4], "Q", hero, colors);
        let solo = self.toggle(s, slot, params[base + 5], "Solo", colors);
        let selector = self.band_selector(
            "fx-eq-band",
            &["1", "2", "3", "4", "5", "6", "7", "8"],
            selected,
            colors,
            compact,
        );
        let controls = self.control_row(vec![enabled, mode, freq, gain, q, solo], compact);
        self.centered_sections(vec![selector, controls], compact)
    }

    /// Three-band compressor: crossovers stay visible at all times while the
    /// low/mid/high selector focuses the seven controls of one band.
    fn multiband_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (_, standard, small) = knob_sizes(compact);
        let crossover = if compact { standard } else { small };
        let low_x = self.knob(
            s,
            slot,
            find_desc(params, "low_hz"),
            if compact { "Low X" } else { "Low X-over" },
            crossover,
            colors,
        );
        let high_x = self.knob(
            s,
            slot,
            find_desc(params, "high_hz"),
            if compact { "High X" } else { "High X-over" },
            crossover,
            colors,
        );
        let selected = s.fx.band.min(2);
        let base = 2 + selected * 7;
        let threshold = self.knob(s, slot, params[base], "Threshold", standard, colors);
        let ratio = self.knob(s, slot, params[base + 1], "Ratio", standard, colors);
        let attack = self.knob(s, slot, params[base + 2], "Attack", standard, colors);
        let release = self.knob(s, slot, params[base + 3], "Release", standard, colors);
        let makeup = self.knob(s, slot, params[base + 4], "Makeup", small, colors);
        let solo = self.toggle(s, slot, params[base + 5], "Solo", colors);
        let bypass = self.toggle(s, slot, params[base + 6], "Bypass", colors);
        let selector = self.band_selector(
            "fx-mb-band",
            &["LOW", "MID", "HIGH"],
            selected,
            colors,
            compact,
        );
        if compact {
            // The bottom strip has enough horizontal room for one dense signal-flow
            // row but not for two tall rows. Keep crossover, band selection and
            // the focused dynamics controls on the same line so labels never run
            // into the footer.
            self.control_row(
                vec![
                    low_x, high_x, selector, threshold, ratio, attack, release, makeup, solo,
                    bypass,
                ],
                compact,
            )
        } else {
            let band_controls = self.control_row(
                vec![threshold, ratio, attack, release, makeup, solo, bypass],
                compact,
            );
            let mut sections = Vec::new();
            #[cfg(feature = "workspace-experimental")]
            {
                // Bind the shared draggable crossover graph to the real
                // low_hz / high_hz processor descriptors. Compact strips keep
                // the existing dense knob row; the tall Devices page has room
                // for the graph, matching Pump's custom-curve policy.
                let model = multiband_model_for_slot(s, slot);
                sections.push(crate::workspace_ui::multiband::view_embedded::<Studio>(
                    s, self.t, &model,
                ));
            }
            // Share the crossover row so the graph and the complete band
            // readouts fit together in the 900 pt Devices window.
            sections.push(self.control_row(vec![low_x, selector, high_x], compact));
            sections.push(band_controls);
            self.centered_sections_gap(sections, compact, 8.)
        }
    }

    /// Pump's custom curve is performance hardware, not a 32-row parameter
    /// table: two engraved banks of sixteen micro-sliders. Points sit above
    /// their tensions so the custom shape can be performed while the preset
    /// rate/depth controls remain visible.
    fn pump_curve_editor(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
    ) -> El {
        let mut points = row().justify_center().center_y().gap(2.0);
        let mut tensions = row().justify_center().center_y().gap(2.0);
        for i in 1..=16 {
            let key = format!("point_{i:02}");
            let tension_key = format!("tension_{i:02}");
            let label = format!("{i:02}");
            points = points.child(self.micro_slider(
                s,
                slot,
                find_desc(params, &key),
                &label,
                colors,
                false,
            ));
            tensions = tensions.child(self.micro_slider(
                s,
                slot,
                find_desc(params, &tension_key),
                &label,
                colors,
                true,
            ));
        }
        col()
            .key("fx-pump-curve-editor")
            .role("group")
            .label("Pump custom curve editor")
            .items_center()
            .gap(4.0)
            .padding(6.0)
            .radius(9.0)
            .fill(Color::BLACK.alpha(0.12))
            .border(1.0, Color::WHITE.alpha(0.045))
            .child(
                text("CUSTOM CURVE   ·   POINTS")
                    .font(CAPTION)
                    .color(colors.ink.mix(colors.enclosure, 0.20)),
            )
            .child(points)
            .child(
                text("TENSION")
                    .font(CAPTION)
                    .color(colors.ink.mix(colors.enclosure, 0.28)),
            )
            .child(tensions)
    }

    /// Pump is a tempo performance effect. Depth is the large center control;
    /// the rate rail exposes the processor's musical curve divisions directly
    /// instead of making the producer step a tiny enum knob. Offset and edge
    /// smoothing are the small shape controls, with the custom curve editor
    /// below on the tall page.
    fn pump_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let rate = self.choice_strip(s, slot, find_desc(params, "curve"), "Rate", colors, compact);
        let depth = self.knob(s, slot, find_desc(params, "depth"), "Depth", hero, colors);
        let offset = self.knob(
            s,
            slot,
            find_desc(params, "offset"),
            "Offset",
            standard,
            colors,
        );
        let smoothing = self.knob(
            s,
            slot,
            find_desc(params, "smoothing_ms"),
            "Smooth",
            small,
            colors,
        );
        let performance = self.control_row(vec![rate, depth, offset, smoothing], compact);
        if compact {
            // The bottom rack keeps the playable surface. Deep custom-curve
            // editing stays on the tall Devices page rather than clipping a
            // miniature row of thirty-two controls into the footer.
            performance
        } else {
            self.centered_sections_gap(
                vec![performance, self.pump_curve_editor(s, slot, params, colors)],
                compact,
                14.0,
            )
        }
    }

    /// Squash uses the same focused-band hardware idiom as the multiband
    /// compressor, but the detail rank is explicitly upward/downward: the two
    /// threshold/ratio pairs sit side by side around the band gain. Depth is
    /// the global hero because it scales the entire upward/downward system.
    fn squash_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let hero = if compact { 42. } else { hero };
        let depth = self.knob(s, slot, find_desc(params, "depth"), "Depth", hero, colors);
        let input = self.knob(
            s,
            slot,
            find_desc(params, "input_db"),
            "Input",
            standard,
            colors,
        );
        let output = self.knob(
            s,
            slot,
            find_desc(params, "output_db"),
            "Output",
            standard,
            colors,
        );
        let time = self.knob(s, slot, find_desc(params, "time"), "Time", small, colors);
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", small, colors);
        let low_x = self.knob(
            s,
            slot,
            find_desc(params, "low_hz"),
            if compact { "Low X" } else { "Low X-over" },
            small,
            colors,
        );
        let high_x = self.knob(
            s,
            slot,
            find_desc(params, "high_hz"),
            if compact { "High X" } else { "High X-over" },
            small,
            colors,
        );
        let selected = s.fx.band.min(2);
        let prefix = ["low", "mid", "high"][selected];
        let down_threshold = self.knob(
            s,
            slot,
            find_desc(params, &format!("{prefix}_down_threshold_db")),
            "Down TH",
            standard,
            colors,
        );
        let down_ratio = self.knob(
            s,
            slot,
            find_desc(params, &format!("{prefix}_down_ratio")),
            "Down ratio",
            small,
            colors,
        );
        let up_threshold = self.knob(
            s,
            slot,
            find_desc(params, &format!("{prefix}_up_threshold_db")),
            "Up TH",
            standard,
            colors,
        );
        let up_ratio = self.knob(
            s,
            slot,
            find_desc(params, &format!("{prefix}_up_ratio")),
            "Up ratio",
            small,
            colors,
        );
        let gain = self.knob(
            s,
            slot,
            find_desc(params, &format!("{prefix}_gain_db")),
            "Band gain",
            small,
            colors,
        );
        let solo = self.toggle(
            s,
            slot,
            find_desc(params, &format!("{prefix}_solo")),
            "Solo",
            colors,
        );
        let bypass = self.toggle(
            s,
            slot,
            find_desc(params, &format!("{prefix}_bypass")),
            "Bypass",
            colors,
        );
        let detector_key =
            self.choice_strip(s, slot, find_desc(params, "key"), "Key", colors, compact);
        let selector = self.band_selector(
            "fx-squash-band",
            &["LOW", "MID", "HIGH"],
            selected,
            colors,
            compact,
        );
        if compact {
            col()
                .justify_center()
                .gap(5.)
                .child(self.control_row(
                    vec![
                        depth,
                        low_x,
                        high_x,
                        selector,
                        down_threshold,
                        up_threshold,
                        solo,
                        bypass,
                    ],
                    compact,
                ))
                .child(self.control_row(
                    vec![
                        input,
                        output,
                        time,
                        mix,
                        down_ratio,
                        up_ratio,
                        gain,
                        detector_key,
                    ],
                    compact,
                ))
        } else {
            self.centered_sections_gap(
                vec![
                    self.control_row(vec![input, depth, output], compact),
                    self.control_row(vec![time, mix, low_x, high_x], compact),
                    selector,
                    self.control_row(
                        vec![
                            down_threshold,
                            down_ratio,
                            up_threshold,
                            up_ratio,
                            gain,
                            solo,
                            bypass,
                            detector_key,
                        ],
                        compact,
                    )
                    .gap(7.),
                ],
                compact,
                7.0,
            )
        }
    }

    /// Auto Filter is played from the cutoff. The center rank is a filter
    /// triangle — resonance and drive flanking cutoff — while the modulation
    /// rank keeps shape, synced division, free rate, depth and phase in signal
    /// order. Follower controls form their own detector rank.
    fn auto_filter_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let mode_desc = find_desc(params, "mode");
        let mode = if compact {
            self.knob(s, slot, mode_desc, "Mode", small, colors)
        } else {
            self.choice_strip(s, slot, mode_desc, "Mode", colors, compact)
        };
        let cutoff = self.knob(
            s,
            slot,
            find_desc(params, "cutoff_hz"),
            "Cutoff",
            if compact { 42. } else { hero },
            colors,
        );
        let resonance = self.knob(
            s,
            slot,
            find_desc(params, "resonance"),
            "Resonance",
            standard,
            colors,
        );
        let drive = self.knob(
            s,
            slot,
            find_desc(params, "drive_db"),
            "Drive",
            if compact { small } else { standard },
            colors,
        );
        let vowel = self.knob(s, slot, find_desc(params, "vowel"), "Vowel", small, colors);
        let shape = self.knob(
            s,
            slot,
            find_desc(params, "lfo_shape"),
            "LFO shape",
            small,
            colors,
        );
        let division = self.knob(
            s,
            slot,
            find_desc(params, "lfo_sync"),
            "Division",
            small,
            colors,
        );
        let rate = self.knob(
            s,
            slot,
            find_desc(params, "lfo_rate_hz"),
            "Free rate",
            standard,
            colors,
        );
        let lfo_depth = self.knob(
            s,
            slot,
            find_desc(params, "lfo_depth"),
            "LFO depth",
            standard,
            colors,
        );
        let phase = self.knob(
            s,
            slot,
            find_desc(params, "lfo_phase_deg"),
            "Phase",
            small,
            colors,
        );
        let follower = self.knob(
            s,
            slot,
            find_desc(params, "follower_amount"),
            "Follower",
            if compact { standard } else { small },
            colors,
        );
        let attack = self.knob(
            s,
            slot,
            find_desc(params, "follower_attack_ms"),
            "Follow atk",
            small,
            colors,
        );
        let release = self.knob(
            s,
            slot,
            find_desc(params, "follower_release_ms"),
            "Follow rel",
            small,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", small, colors);
        if compact {
            col()
                .justify_center()
                .gap(5.)
                .child(self.control_row(
                    vec![
                        mode, cutoff, resonance, shape, division, rate, lfo_depth, mix,
                    ],
                    compact,
                ))
                .child(self.control_row(
                    vec![drive, vowel, phase, follower, attack, release],
                    compact,
                ))
        } else {
            self.centered_sections_gap(
                vec![
                    self.control_row(vec![mode, vowel], compact),
                    self.control_row(vec![resonance, cutoff, drive], compact),
                    self.control_row(vec![shape, division, rate, lfo_depth, phase], compact),
                    self.control_row(vec![follower, attack, release, mix], compact),
                ],
                compact,
                6.0,
            )
        }
    }

    /// Shaper is a drive box with a curve rail. The seven algorithms are
    /// direct selector buttons; drive owns the middle, and bias/output/mix plus
    /// oversampling form the lower engineering rank.
    fn shaper_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let curve = self.choice_strip(
            s,
            slot,
            find_desc(params, "curve"),
            "Curve",
            colors,
            compact,
        );
        let drive = self.knob(
            s,
            slot,
            find_desc(params, "drive_db"),
            "Drive",
            hero,
            colors,
        );
        let bias = self.knob(
            s,
            slot,
            find_desc(params, "bias"),
            "Bias",
            if compact { small } else { standard },
            colors,
        );
        let output = self.knob(
            s,
            slot,
            find_desc(params, "output_db"),
            "Output",
            standard,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", standard, colors);
        let oversample = self.knob(
            s,
            slot,
            find_desc(params, "oversample"),
            "Oversample",
            small,
            colors,
        );
        if compact {
            self.control_row(vec![curve, drive, bias, output, mix, oversample], compact)
        } else {
            let controls = self.centered_sections_gap(
                vec![
                    curve,
                    drive,
                    self.control_row(vec![bias, output, mix, oversample], compact),
                ],
                compact,
                16.0,
            );
            // The tall Devices page has room for the six controls beside a
            // static analytical transfer display derived from those same live
            // parameters. The compact bottom-rack key row above stays single-
            // rank and omits the graph rather than clipping it.
            #[cfg(feature = "workspace-experimental")]
            {
                let model = shaper_transfer_model(
                    slot.id(),
                    slot.params(),
                    s.song.ctl.document_revision(),
                );
                row()
                    .key("fx-shaper-tall")
                    .center_y()
                    .justify_center()
                    .gap(10.0)
                    .child(controls)
                    .child(crate::workspace_ui::transfer::view_embedded::<Studio>(
                        self.t,
                        &model,
                    ))
            }
            #[cfg(not(feature = "workspace-experimental"))]
            {
                controls
            }
        }
    }

    /// Crush's two destructive dimensions are twin performance knobs: vertical
    /// bit resolution and horizontal sample rate. Jitter, anti-alias and mix
    /// are deliberately smaller because they are set-up controls rather than
    /// the gesture producers automate during a drop.
    fn crush_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, _) = knob_sizes(compact);
        let bits = self.knob(s, slot, find_desc(params, "bits"), "Bits", hero, colors);
        let rate = self.knob(s, slot, find_desc(params, "rate_hz"), "Rate", hero, colors);
        let jitter = self.knob(
            s,
            slot,
            find_desc(params, "jitter"),
            "Jitter",
            standard,
            colors,
        );
        let anti_alias = self.toggle(
            s,
            slot,
            find_desc(params, "anti_alias"),
            "Anti-alias",
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", standard, colors);
        if compact {
            self.control_row(vec![bits, rate, jitter, anti_alias, mix], compact)
        } else {
            self.centered_sections_gap(
                vec![
                    self.control_row(vec![bits, rate], compact),
                    self.control_row(vec![jitter, anti_alias, mix], compact),
                ],
                compact,
                28.0,
            )
        }
    }

    /// Frequency Shifter keeps the musical shift interval dominant. Fine and
    /// ring-carrier flank it because exactly one of them is normally relevant
    /// in the selected shift/ring mode; feedback and mix are the output rank.
    /// The layout is descriptor-driven and becomes active when the NL2
    /// processor registry lands in this branch.
    fn freq_shift_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let mode = self.choice_strip(s, slot, find_desc(params, "mode"), "Mode", colors, compact);
        let shift = self.knob(
            s,
            slot,
            find_desc(params, "shift_hz"),
            "Shift",
            hero,
            colors,
        );
        let fine = self.knob(
            s,
            slot,
            find_desc(params, "fine_hz"),
            "Fine",
            standard,
            colors,
        );
        let carrier = self.knob(
            s,
            slot,
            find_desc(params, "carrier_hz"),
            "Carrier",
            standard,
            colors,
        );
        let feedback = self.knob(
            s,
            slot,
            find_desc(params, "feedback"),
            "Feedback",
            small,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", standard, colors);
        if compact {
            self.control_row(vec![mode, shift, fine, carrier, feedback, mix], compact)
        } else {
            self.centered_sections_gap(
                vec![
                    mode,
                    self.control_row(vec![fine, shift, carrier], compact),
                    self.control_row(vec![feedback, mix], compact),
                ],
                compact,
                18.0,
            )
        }
    }

    /// Transient is deliberately simple hardware: attack and sustain are a
    /// matched pair of large bipolar controls, with mix and output as the
    /// lower safety rank. The NL2 descriptor table has no separate sensitivity
    /// control; the detector contrast is internal rather than fake UI.
    fn transient_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, _) = knob_sizes(compact);
        let attack = self.knob(
            s,
            slot,
            find_desc(params, "attack_db"),
            "Attack",
            hero,
            colors,
        );
        let sustain = self.knob(
            s,
            slot,
            find_desc(params, "sustain_db"),
            "Sustain",
            hero,
            colors,
        );
        let mix = self.knob(s, slot, find_desc(params, "mix"), "Mix", standard, colors);
        let output = self.knob(
            s,
            slot,
            find_desc(params, "output_db"),
            "Output",
            standard,
            colors,
        );
        if compact {
            self.control_row(vec![attack, sustain, mix, output], compact)
        } else {
            self.centered_sections_gap(
                vec![
                    self.control_row(vec![attack, sustain], compact),
                    self.control_row(vec![mix, output], compact),
                ],
                compact,
                32.0,
            )
        }
    }

    /// A-E-I-O-U position scale for Formant's continuous morph control. The
    /// knob remains the editor; this scale makes the otherwise unitless 0..1
    /// position legible as vowel hardware.
    fn vowel_scale(&self, slot: &DeviceSlot, desc: ParamDesc, colors: PedalColors) -> El {
        let width = 260.0;
        let height = 34.0;
        let value = desc.clamp(slot.params().get(desc.key).unwrap_or(desc.default));
        let normalized = desc.normalize(value);
        let left = 18.0;
        let right = width - 18.0;
        let y = 10.0;
        let x = left + normalized * (right - left);
        let mut shape = Shape::new().line(
            [left, y],
            [right, y],
            1.2,
            LineCap::Round,
            colors.ink.alpha(0.24),
        );
        for i in 0..5 {
            let tick_x = left + i as f32 * (right - left) / 4.0;
            shape = shape.segment(
                [tick_x, y - 3.5],
                [tick_x, y + 3.5],
                1.2,
                LineCap::Round,
                colors.ink.alpha(0.28),
            );
        }
        shape = shape.segment(
            [x, y - 6.0],
            [x, y + 6.0],
            3.0,
            LineCap::Round,
            colors.accent,
        );
        let mut out = el()
            .size(width, height)
            .child(canvas(shape).size(width, height).absolute(0.0, 0.0));
        for (i, vowel) in ["A", "E", "I", "O", "U"].iter().enumerate() {
            let tick_x = left + i as f32 * (right - left) / 4.0;
            out = out.child(
                text((*vowel).to_owned())
                    .font(CAPTION)
                    .color(colors.ink)
                    .absolute(tick_x - 3.0, 18.0),
            );
        }
        out
    }

    /// Formant is vowel hardware first and comb hardware second. Morph is the
    /// large center macro with an A/E/I/O/U position scale; shift and resonance
    /// flank it. The lower rank owns the comb tuning, frequency/note and signed
    /// feedback controls.
    fn formant_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = knob_sizes(compact);
        let mode = self.choice_strip(s, slot, find_desc(params, "mode"), "Mode", colors, compact);
        let tuning = self.choice_strip(
            s,
            slot,
            find_desc(params, "tuning"),
            "Comb tune",
            colors,
            compact,
        );
        let morph_desc = find_desc(params, "morph");
        let morph = self.knob(s, slot, morph_desc, "Vowel", hero, colors);
        let shift = self.knob(
            s,
            slot,
            find_desc(params, "shift_st"),
            "Shift",
            standard,
            colors,
        );
        let resonance = self.knob(
            s,
            slot,
            find_desc(params, "resonance"),
            "Resonance",
            standard,
            colors,
        );
        let frequency = self.knob(
            s,
            slot,
            find_desc(params, "frequency_hz"),
            "Comb freq",
            standard,
            colors,
        );
        let note = self.knob(
            s,
            slot,
            find_desc(params, "note"),
            "Comb note",
            small,
            colors,
        );
        let feedback = self.knob(
            s,
            slot,
            find_desc(params, "feedback"),
            "Feedback",
            standard,
            colors,
        );
        if compact {
            // The note alternative is the one advanced comb control omitted
            // in the bottom slot; frequency covering remains because it is the
            // tuning mode's direct performance control.
            self.control_row(
                vec![mode, morph, shift, resonance, tuning, frequency, feedback],
                compact,
            )
        } else {
            self.centered_sections_gap(
                vec![
                    self.control_row(vec![mode, tuning], compact),
                    self.control_row(vec![shift, morph, resonance], compact),
                    self.vowel_scale(slot, morph_desc, colors),
                    self.control_row(vec![frequency, note, feedback], compact),
                ],
                compact,
                8.0,
            )
        }
    }

    /// Data-driven compatibility pedal for devices that do not have bespoke
    /// hardware layouts yet. Every published descriptor remains editable with
    /// the same knob control machinery as the bespoke pedals; large grids use
    /// the pedal's own scroll viewport instead of overflowing the enclosure.
    fn generic_layout(
        &self,
        kind: BuiltinKind,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        if params.is_empty() {
            return col()
                .items_center()
                .justify_center()
                .gap(if compact { 4.0 } else { 7.0 })
                .child(text("Reserved built-in").font(SECTION).color(colors.ink))
                .child(
                    text(format!(
                        "{} is preserved in projects, but this build does not publish an editable processor for it.",
                        kind.label()
                    ))
                    .font(CAPTION)
                    .color(colors.ink.mix(colors.enclosure, 0.28))
                    .wrap(),
                );
        }

        let (_, standard, small) = knob_sizes(compact);
        let size = if params.len() <= 8 { standard } else { small };
        let scrollable = if compact {
            params.len() > 4
        } else {
            params.len() > 16
        };
        let mut grid = col()
            .items_center()
            .justify_center()
            .gap(if compact { 5.0 } else { 9.0 });
        if scrollable {
            grid = grid.child(
                text(format!(
                    "{} controls   ·   wheel over empty enamel to scroll",
                    params.len()
                ))
                .font(CAPTION)
                .color(colors.ink.mix(colors.enclosure, 0.22)),
            );
        }
        for chunk in params.chunks(4) {
            let mut controls = Vec::with_capacity(chunk.len());
            for desc in chunk.iter().copied() {
                let boolean = desc.choices.len() == 2
                    && desc.choices.first() == Some(&"off")
                    && desc.choices.get(1) == Some(&"on");
                controls.push(if boolean {
                    self.toggle(s, slot, desc, desc.name, colors)
                } else {
                    self.knob(s, slot, desc, desc.name, size, colors)
                });
            }
            grid = grid.child(self.control_row(controls, compact));
        }
        if !scrollable {
            return grid;
        }
        col()
            .key(format!("fx-generic-scroll-{}", kind.type_str()))
            .role("group")
            .label(format!("{} parameter grid", kind.label()))
            .w_full()
            .h_full()
            .scroll(ScrollSpec::default())
            .child(grid)
    }

    /// First migrated pedal: the classic drive box. Hero drive in the middle,
    /// tone and output at its sides, mode and parallel mix as smaller controls.
    fn saturation_layout(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        let (hero, standard, small) = if compact {
            (58.0, 43.0, 35.0)
        } else {
            (76.0, 54.0, 42.0)
        };
        let find = |key| {
            params
                .iter()
                .copied()
                .find(|d| d.key == key)
                .unwrap_or(params[0])
        };
        if compact {
            row()
                .flex_wrap()
                .justify_center()
                .center_y()
                .gap(7.0)
                .child(self.knob(s, slot, find("mode"), "Mode", small, colors))
                .child(self.knob(s, slot, find("tone"), "Tone", standard, colors))
                .child(self.knob(s, slot, find("drive_db"), "Drive", hero, colors))
                .child(self.knob(s, slot, find("output_db"), "Output", standard, colors))
                .child(self.knob(s, slot, find("mix"), "Mix", small, colors))
        } else {
            let mode_mix = row()
                .items_center()
                .gap(18.0)
                .child(self.knob(s, slot, find("mode"), "Mode", small, colors))
                .child(self.knob(s, slot, find("mix"), "Mix", small, colors));
            let tone_output = row()
                .items_center()
                .gap(24.0)
                .child(self.knob(s, slot, find("tone"), "Tone", standard, colors))
                .child(self.knob(s, slot, find("output_db"), "Output", standard, colors));
            // Mode and mix share the top rank so the tall enclosure stays
            // within the Devices page while Drive keeps the large centre stage.
            // The clipped-wave engraving is supplied by pedal_motif behind the
            // controls rather than consuming a fifth vertical rank.
            col()
                .items_center()
                .gap(10.0)
                .child(mode_mix)
                .child(self.knob(s, slot, find("drive_db"), "Drive", hero, colors))
                .child(tone_output)
        }
    }

    /// Keep the same five controls and tab order as the page grows. In a
    /// shallow editor they share a row; taller editors put a pair on each
    /// side of the main dial. Leave room for both lines of each readout.
    fn page_knobs(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        params: &'static [ParamDesc],
        colors: PedalColors,
        controls: [(&str, &str); 5],
        (w, h): (f32, f32),
    ) -> El {
        let stacked = h >= 260.;
        let (main, side, small) = if stacked {
            (
                (h * 0.45).min(164.),
                (h * 0.24).min(96.),
                (h * 0.21).min(84.),
            )
        } else {
            (92., 66., 52.)
        };
        let rack = Rack {
            compact: false,
            ..*self
        };
        let dial = |i: usize, size| {
            let (key, label) = controls[i];
            rack.knob(s, slot, find_desc(params, key), label, size, colors)
        };
        let bank = row().key("fx-page-knobs").justify_center().center_y();
        if !stacked {
            return bank
                .gap(((w - 510.) / 5.).clamp(12., 44.))
                .child(dial(0, small))
                .child(dial(1, side))
                .child(dial(2, main))
                .child(dial(3, side))
                .child(dial(4, small));
        }
        let pair = || col().items_center().gap((h * 0.12).min(56.));
        bank.gap(((w - 460.) / 3.).clamp(24., 128.))
            .child(pair().child(dial(0, small)).child(dial(1, side)))
            .child(dial(2, main))
            .child(pair().child(dial(3, side)).child(dial(4, small)))
    }

    fn pedal_content(
        &self,
        s: &Studio,
        slot: &DeviceSlot,
        kind: BuiltinKind,
        params: &'static [ParamDesc],
        colors: PedalColors,
        compact: bool,
    ) -> El {
        match kind {
            BuiltinKind::GainPan => self.gain_pan_layout(s, slot, params, colors, compact),
            BuiltinKind::Filter => self.filter_layout(s, slot, params, colors, compact),
            BuiltinKind::Saturation | BuiltinKind::Distortion => {
                self.saturation_layout(s, slot, params, colors, compact)
            }
            BuiltinKind::Compressor => self.compressor_layout(s, slot, params, colors, compact),
            BuiltinKind::Reverb => self.reverb_layout(s, slot, params, colors, compact),
            BuiltinKind::Delay => self.delay_layout(s, slot, params, colors, compact),
            BuiltinKind::Chorus | BuiltinKind::Flanger | BuiltinKind::Phaser => {
                self.modulation_layout(kind, s, slot, params, colors, compact)
            }
            BuiltinKind::Gate => self.gate_layout(s, slot, params, colors, compact),
            BuiltinKind::DeEsser => self.deesser_layout(s, slot, params, colors, compact),
            BuiltinKind::Equalizer => self.equalizer_layout(s, slot, params, colors, compact),
            BuiltinKind::Multiband => self.multiband_layout(s, slot, params, colors, compact),
            BuiltinKind::Limiter => self.limiter_layout(s, slot, params, colors, compact),
            BuiltinKind::Imager => self.imager_layout(s, slot, params, colors, compact),
            BuiltinKind::Squash => self.squash_layout(s, slot, params, colors, compact),
            BuiltinKind::Shaper => self.shaper_layout(s, slot, params, colors, compact),
            BuiltinKind::Crush => self.crush_layout(s, slot, params, colors, compact),
            BuiltinKind::AutoFilter => self.auto_filter_layout(s, slot, params, colors, compact),
            BuiltinKind::Pump => self.pump_layout(s, slot, params, colors, compact),
            // X6-X8 are NL2 processors and are still reserved in this branch:
            // their descriptor tables are empty and they do not appear in the
            // insertion library. Keep the reserved fallback until the registry
            // integration lands, then these layouts activate without another
            // frontend contract change.
            BuiltinKind::FreqShift if !params.is_empty() => {
                self.freq_shift_layout(s, slot, params, colors, compact)
            }
            BuiltinKind::Transient if !params.is_empty() => {
                self.transient_layout(s, slot, params, colors, compact)
            }
            BuiltinKind::Formant if !params.is_empty() => {
                self.formant_layout(s, slot, params, colors, compact)
            }
            BuiltinKind::FreqShift | BuiltinKind::Transient | BuiltinKind::Formant => {
                self.generic_layout(kind, s, slot, params, colors, compact)
            }
        }
    }

    fn inspector(&self, s: &Studio, w: f32, h: f32) -> El {
        if self.forge {
            return super::forge::view(s, w, h);
        }
        let t = self.t;
        let panel = el().size(w, h).fill(t.panel).radius(t.panel_radius);
        let i = self.index;
        let Some(slot) = self.slots.get(i) else {
            return panel.center().child(
                text(if self.locked {
                    "Frozen track"
                } else {
                    "Choose a built-in on the right to add an insert"
                })
                .font(SECTION)
                .color(t.secondary),
            );
        };
        let DeviceKind::Builtin(kind) = slot.kind() else {
            return crate::plugins::device_panel(s, slot, self.locked, w, h);
        };
        let target = self.target;
        let device = slot.id();
        let movable = !self.locked;
        let params = rizz_dsp::builtin_params(*kind);
        let colors = pedal_colors(*kind);
        let workspace_page = cfg!(feature = "workspace-experimental") && self.full_page;
        let bank = match kind {
            BuiltinKind::Saturation | BuiltinKind::Distortion => Some([
                ("mode", "Mode"),
                ("tone", "Tone"),
                ("drive_db", "Drive"),
                ("output_db", "Output"),
                ("mix", "Mix"),
            ]),
            BuiltinKind::Filter => Some([
                ("mode", "Mode"),
                ("slope", "Slope"),
                ("freq_hz", "Frequency"),
                ("q", "Resonance"),
                ("gain_db", "Gain"),
            ]),
            _ => None,
        }
        .filter(|_| workspace_page && w >= 640. && h >= 240.);
        // Compact means the bottom rack, where even a generous slot leaves only
        // a few hundred points inside the pedal. The Devices page inspector is
        // usually ~520 pt tall; treating that as compact collapsed every pedal
        // into one sparse horizontal row. At roughly 480 pt and up there is
        // enough room for the ranked tall-page layouts and their engravings.
        let compact = h < 480.0;
        let inset = if compact { 6.0 } else { 10.0 };
        let available_w = (w - 2.0 * inset).max(1.0);
        let available_h = (h - 2.0 * inset).max(1.0);
        let (pedal_w, pedal_h) = if bank.is_some() {
            (available_w.min(880.), available_h.min(640.))
        } else if compact {
            (available_w, available_h)
        } else {
            // Simple drive boxes read best as portrait pedals on the tall Devices
            // page. Complex pedals keep the full horizontal enclosure and are
            // handled by their own layouts below.
            let max_w = match kind {
                BuiltinKind::GainPan
                | BuiltinKind::Filter
                | BuiltinKind::Saturation
                | BuiltinKind::Distortion
                | BuiltinKind::Chorus
                | BuiltinKind::Flanger
                | BuiltinKind::Phaser
                | BuiltinKind::Gate
                | BuiltinKind::DeEsser
                | BuiltinKind::Limiter
                | BuiltinKind::Imager => 560.0,
                BuiltinKind::Delay | BuiltinKind::Reverb => 700.0,
                // The compressor's eight controls form one signal row plus a
                // two-control detector rank. Letting it stretch across the
                // whole inspector only adds empty enamel at the ends.
                BuiltinKind::Compressor => 780.0,
                // Multiband has more hardware than the compressor, but its
                // band controls still form one centered rank; a full-width
                // enclosure only adds empty wings beyond the solo/bypass jacks.
                BuiltinKind::Multiband => 820.0,
                // NL1/NL2 pedals are intentionally sized to their designed
                // control ranks. In particular the simple two/four-knob boxes
                // should read as hardware rather than as tiny islands floating
                // in a full-width enamel sheet.
                BuiltinKind::Pump | BuiltinKind::Squash | BuiltinKind::AutoFilter => 840.0,
                BuiltinKind::Shaper
                | BuiltinKind::Crush
                | BuiltinKind::FreqShift
                | BuiltinKind::Formant => 680.0,
                BuiltinKind::Transient => 560.0,
                _ => available_w,
            };
            (available_w.min(max_w), available_h.min(640.0))
        };
        let pedal_x = (w - pedal_w) / 2.0;
        let pedal_y = (h - pedal_h) / 2.0;
        let header_h = if compact { 30.0 } else { 38.0 };
        let footer_h = if compact { 34.0 } else { 44.0 };

        let mut operations = row().center_y().gap(5.0);
        for (key, arrow, direction, dest) in [
            ("fx-up", "←", "earlier", i.checked_sub(1)),
            ("fx-down", "→", "later", Some(i + 1)),
        ] {
            let dest = dest.filter(|n| *n < self.slots.len());
            let action = format!(
                "Move {} (insert {}) {direction} in the chain",
                kind.label(),
                i + 1
            );
            operations = operations.child(
                button(
                    t,
                    key,
                    arrow,
                    if compact { 40.0 } else { 48.0 },
                    false,
                    movable && dest.is_some(),
                    move |s| {
                        if let Some(index) = dest {
                            s.fx.device = Some(device);
                            s.fx.reveal = Some(device);
                            s.fx.card_reveal = Some(device);
                            s.run(|c| c.move_builtin(target, device, index));
                        }
                    },
                )
                .label(action.clone())
                .help(action)
                .h(24.0),
            );
        }
        operations = operations.child(
            button(
                t,
                "fx-remove",
                "Remove",
                if compact { 58.0 } else { 68.0 },
                false,
                movable,
                move |s| s.run(|c| c.remove_builtin(target, device)),
            )
            .h(24.0),
        );

        let key_visible =
            matches!(target, DeviceTarget::Track(_)) && rizz_dsp::key::supports_key(*kind);
        let assignment = match target {
            DeviceTarget::Track(owner) if key_visible => key_assignment(s, owner, slot),
            _ => None,
        };

        let pad = if compact { 8.0 } else { 14.0 };
        let gap = if compact { 3.0 } else { 8.0 };
        let content_size = (
            (pedal_w - 2.0 * pad).max(1.0),
            (pedal_h - 2.0 * pad - header_h - footer_h - 2.0 * gap).max(1.0),
        );
        // In a narrow dock, keep the switch and optional KEY jack beside
        // the name. The existing footer can take the entire action group.
        let narrow = content_size.0 < 500.;
        let mut header = row()
            .h(header_h)
            .center_y()
            .gap(if compact { 8.0 } else { 10.0 })
            .child(
                text(kind.label())
                    .key("fx-device-name")
                    .font(SECTION)
                    .color(colors.ink)
                    .max_w((content_size.0 - if key_visible { 188. } else { 120. }).max(1.))
                    .truncate()
                    .help_when_truncated(kind.label()),
            )
            .child(self.bypass_switch(slot, colors, compact));
        if key_visible {
            header = header.child(key_badge(
                colors,
                device,
                kind.label(),
                assignment.as_ref(),
                self.locked,
                compact,
            ));
        }
        let viewport = match kind {
            BuiltinKind::Equalizer => Some("fx-eq-scroll"),
            BuiltinKind::Multiband => Some("fx-multiband-scroll"),
            BuiltinKind::Squash => Some("fx-squash-scroll"),
            BuiltinKind::AutoFilter => Some("fx-auto-filter-scroll"),
            BuiltinKind::Shaper if compact => Some("fx-shaper-scroll"),
            BuiltinKind::Saturation if compact => Some("fx-saturation-scroll"),
            _ => None,
        };
        // Reserve both compact rows before the first measurement, even in
        // the shallow rack. Each knob has two 12 pt lines and two 1 pt gaps.
        let min_rows = if compact && matches!(kind, BuiltinKind::Squash | BuiltinKind::AutoFilter) {
            (42. + 26.) + 5. + (38. + 26.)
        } else {
            0.
        };
        let content = if let Some(controls) = bank {
            self.page_knobs(s, slot, params, colors, controls, content_size)
        } else if let Some(key) = viewport {
            // Only the rows scroll. Let them grow past the viewport when a
            // narrower dock wraps controls or the graph opens exact entry.
            let (width, height) = content_size;
            let rack = Rack { compact, ..*self };
            let mut control_rows = rack.pedal_content(s, slot, *kind, params, colors, compact);
            if *kind == BuiltinKind::Equalizer && width >= 340. && height >= 240. {
                let graph = eq::graph(&rack, s, slot, colors, content_size);
                control_rows = rack.centered_sections(vec![graph, control_rows], compact);
            }
            let rows = control_rows
                .w(width)
                .min_h(height.max(min_rows))
                .on_layout_tx(move |s: &mut Studio, [_, _, _, measured], tx| {
                    let overflow = (measured > height + 0.5).then_some(device);
                    if s.fx.overflow != overflow {
                        s.fx.overflow = overflow;
                        tx.instant();
                    }
                });
            col()
                .key(key)
                .size(width, height)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(3.)
                .child(rows)
        } else {
            self.pedal_content(s, slot, *kind, params, colors, compact)
        }
        .grow(1.0)
        .min_h(0.0);
        let detail = assignment.as_ref().map_or_else(
            || format!("{} parameters", params.len()),
            |a| format!("Key assigned · {} · {}", a.tap, a.detector),
        );
        let scrolling = min_rows > content_size.1 || s.fx.overflow == Some(device);
        let detail = if viewport.is_some() && scrolling {
            let hint = if content_size.0 < 380. {
                "Scroll ↕"
            } else {
                "Scroll ↕ between knobs"
            };
            text(format!("{hint} · {detail}")).key("fx-controls-scroll-hint")
        } else {
            text(detail.clone())
        }
        .font(CAPTION)
        .color(colors.ink)
        .max_w((content_size.0 - if narrow { 190. } else { 0. }).max(1.))
        .truncate()
        .help_when_truncated(detail);
        let mut footer = row().h(footer_h).center_y().gap(8.0);
        if narrow {
            footer = footer.child(detail).child(spacer()).child(operations);
        } else {
            header = header.child(spacer()).child(operations);
            if bank.is_some() && movable {
                footer = footer.child(
                    text("Drag to adjust   ·   Shift fine   ·   Double-click resets")
                        .font(CAPTION)
                        .color(colors.ink),
                );
            }
            footer = footer.child(spacer()).child(detail);
        }

        let mut pedal = col()
            .key(format!("fx-pedal-{}", kind.type_str()))
            .role("group")
            .label(format!(
                "{} device, insert {} of {}",
                kind.label(),
                i + 1,
                self.slots.len()
            ))
            .size(pedal_w, pedal_h)
            .padding(if compact { 8.0 } else { 14.0 })
            .gap(if compact { 3.0 } else { 8.0 })
            .fill(colors.enclosure)
            .gradient(colors.light(), colors.dark())
            .radius(if compact { 14.0 } else { 20.0 })
            .border(1.4, colors.edge)
            .shadow(7.0, 22.0, Color::BLACK.alpha(0.48))
            .clip_rounded(if compact { 14.0 } else { 20.0 });
        // Keep data displays legible: no decorative response curves behind
        // the workspace editor's controls or processor-specific graphs.
        if !compact && !workspace_page {
            pedal = pedal.child(pedal_motif(*kind, colors, pedal_w, pedal_h));
        }
        let pedal = pedal
            .child(header)
            .child(content)
            .child(footer)
            .child(screw(7.0, 7.0, colors))
            .child(screw(pedal_w - 15.0, 7.0, colors))
            .child(screw(7.0, pedal_h - 15.0, colors))
            .child(screw(pedal_w - 15.0, pedal_h - 15.0, colors));

        panel.child(pedal.absolute(pedal_x, pedal_y))
    }
}

#[cfg(feature = "workspace-experimental")]
fn multiband_key(device: DeviceId) -> String {
    format!("mb-{device}")
}

#[cfg(feature = "workspace-experimental")]
fn find_multiband<'a>(s: &'a Studio, key: &str) -> Option<(DeviceTarget, &'a DeviceSlot)> {
    let doc = s.song.doc();
    for track in doc.tracks() {
        for slot in track.devices() {
            if multiband_key(slot.id()) == key
                && matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Multiband))
            {
                let slot: &DeviceSlot = slot;
                return Some((DeviceTarget::Track(track.id()), slot));
            }
        }
    }
    for slot in doc.master().devices() {
        if multiband_key(slot.id()) == key
            && matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Multiband))
        {
            let slot: &DeviceSlot = slot;
            return Some((DeviceTarget::Master, slot));
        }
    }
    None
}

#[cfg(feature = "workspace-experimental")]
fn multiband_param(crossover: crate::workspace_ui::multiband::Crossover) -> &'static str {
    use crate::workspace_ui::multiband::Crossover;
    match crossover {
        Crossover::Low => "low_hz",
        Crossover::High => "high_hz",
    }
}

#[cfg(feature = "workspace-experimental")]
fn multiband_model_for_slot(
    s: &Studio,
    slot: &DeviceSlot,
) -> crate::workspace_ui::multiband::MultibandModel {
    use crate::workspace_ui::multiband::{Crossover, MultibandModel, clamp_crossover};
    let params = rizz_dsp::builtin_params(BuiltinKind::Multiband);
    let low = find_desc(params, "low_hz");
    let high = find_desc(params, "high_hz");
    let raw_low = low.clamp(slot.params().get("low_hz").unwrap_or(low.default));
    let raw_high = high.clamp(slot.params().get("high_hz").unwrap_or(high.default));
    let mut model = MultibandModel {
        key: multiband_key(slot.id()),
        crossover_low: raw_low,
        crossover_high: raw_high,
        // No authentic per-band gain-reduction measurement reaches the UI.
        // Supplying None renders the component's honest no-data state.
        gain_reduction: [None; 3],
        sample_rate: s.song.ctl.render_rate() as f32,
        revision: s.song.ctl.document_revision(),
        low_min_hz: low.min,
        low_max_hz: low.max,
        high_min_hz: high.min,
        high_max_hz: high.max,
    };
    model.crossover_low = clamp_crossover(&model, Crossover::Low, raw_low);
    model.crossover_high = clamp_crossover(&model, Crossover::High, raw_high);
    model
}

#[cfg(feature = "workspace-experimental")]
fn rollback_multiband(s: &mut Studio, gesture: MultibandGesture) {
    if let Err(error) = s
        .song
        .ctl
        .cancel_builtin_drag(&gesture.start, gesture.device, gesture.key)
    {
        s.notice = error.to_string();
    }
    s.song.ctl.end_gesture();
}

/// Root Escape owner for an open multiband exact-entry field: cancel only the
/// entry, keep the Devices page and restore focus to the crossing readout.
#[cfg(feature = "workspace-experimental")]
pub(crate) fn multiband_escape(s: &mut Studio, tx: &mut rune::Tx) -> bool {
    let Some(target) = s.fx.multiband.ui.entry.clone() else {
        return false;
    };
    crate::workspace_ui::multiband::dispatch_multiband(
        s,
        crate::workspace_ui::multiband::MultibandAction::CancelEntry,
    );
    let name = match target.crossover {
        crate::workspace_ui::multiband::Crossover::Low => "low",
        crate::workspace_ui::multiband::Crossover::High => "high",
    };
    tx.focus(format!("wui-mb-{}-{name}", target.multiband), true);
    tx.instant();
    true
}

/// Cancel an in-flight crossover drag and close any open exact-entry field.
/// Called from the workspace interrupt path before tabs, pages or projects
/// replace the interaction owner.
#[cfg(feature = "workspace-experimental")]
pub(crate) fn interrupt_multiband(s: &mut Studio) {
    let gesture = s.fx.multiband.gesture.take();
    if let Some(gesture) = gesture {
        rollback_multiband(s, gesture);
    }
    let ui = &mut s.fx.multiband.ui;
    ui.drag = None;
    ui.active_crossover = None;
    ui.entry = None;
    ui.entry_revision = None;
    ui.entry_error = None;
}

#[cfg(feature = "workspace-experimental")]
impl crate::workspace_ui::multiband::MultibandHost for Studio {
    fn multiband_ui(&self) -> &crate::workspace_ui::multiband::MultibandUi {
        &self.fx.multiband.ui
    }

    fn multiband_ui_mut(&mut self) -> &mut crate::workspace_ui::multiband::MultibandUi {
        &mut self.fx.multiband.ui
    }

    fn multiband_model(&self, key: &str) -> Option<crate::workspace_ui::multiband::MultibandModel> {
        let (_, slot) = find_multiband(self, key)?;
        Some(multiband_model_for_slot(self, slot))
    }

    fn emit_multiband(&mut self, intent: crate::workspace_ui::multiband::MultibandIntent) {
        use crate::workspace_ui::multiband::{MultibandIntent, clamp_crossover};
        match intent {
            MultibandIntent::BeginGesture {
                multiband,
                crossover,
                gesture_id,
            } => {
                // A second press without a release must never strand the
                // previous live preview or its undo gesture.
                let old = self.fx.multiband.gesture.take();
                if let Some(old) = old {
                    rollback_multiband(self, old);
                }
                let (target, device) = {
                    let Some((target, slot)) = find_multiband(self, &multiband) else {
                        return;
                    };
                    (target, slot.id())
                };
                let key = multiband_param(crossover);
                if crate::forge::pending(self) {
                    self.notice =
                        "Apply or cancel the Forge draft before editing multiband crossovers"
                            .into();
                    return;
                }
                if let DeviceTarget::Track(id) = target {
                    let Some(track) = self.song.doc().track(id) else {
                        return;
                    };
                    if let Err(error) = rizz_engine::freeze::ensure_editable(track) {
                        self.notice = error;
                        return;
                    }
                }
                if self
                    .song
                    .ctl
                    .extensions()
                    .params
                    .get(&device)
                    .is_some_and(|raw| raw.contains_key(key))
                {
                    self.notice = "Unrecognized saved value · parameter is read-only".into();
                    return;
                }
                self.song.ctl.begin_gesture("Adjust multiband crossover");
                let start = self.song.doc().clone();
                self.fx.multiband.gesture = Some(MultibandGesture {
                    gesture_id,
                    multiband,
                    target,
                    device,
                    key,
                    start,
                });
            }
            MultibandIntent::SetCrossover {
                multiband,
                crossover,
                hz,
                gesture_id,
            } => {
                let Some((target, device, key)) = self
                    .fx
                    .multiband
                    .gesture
                    .as_ref()
                    .filter(|g| g.gesture_id == gesture_id && g.multiband == multiband)
                    .map(|g| (g.target, g.device, g.key))
                else {
                    return;
                };
                let Some(model) =
                    <Self as crate::workspace_ui::multiband::MultibandHost>::multiband_model(
                        self, &multiband,
                    )
                else {
                    return;
                };
                let hz = clamp_crossover(&model, crossover, hz);
                self.run(|c| c.set_builtin_param(target, device, key, hz));
            }
            MultibandIntent::EndGesture {
                multiband,
                gesture_id,
            } => {
                let matches = self
                    .fx
                    .multiband
                    .gesture
                    .as_ref()
                    .is_some_and(|g| g.gesture_id == gesture_id && g.multiband == multiband);
                if !matches {
                    return;
                }
                self.fx.multiband.gesture = None;
                self.song.ctl.end_gesture();
            }
            MultibandIntent::CancelGesture {
                multiband,
                gesture_id,
            } => {
                let matches = self
                    .fx
                    .multiband
                    .gesture
                    .as_ref()
                    .is_some_and(|g| g.gesture_id == gesture_id && g.multiband == multiband);
                if !matches {
                    return;
                }
                let gesture = self.fx.multiband.gesture.take();
                let Some(gesture) = gesture else {
                    return;
                };
                rollback_multiband(self, gesture);
            }
        }
    }
}

fn display(desc: ParamDesc, v: f32) -> String {
    if let Some(choice) = desc.choices.get(v as usize) {
        return match (desc.key, *choice) {
            ("slope", "db_12") => "12 dB/oct".into(),
            ("slope", "db_24") => "24 dB/oct".into(),
            _ => choice.replace('_', " "),
        };
    }
    match desc.unit {
        ParamUnit::Db => format!("{v:+.1} dB"),
        ParamUnit::Hz if v >= 1000. => format!("{:.2} kHz", v / 1000.),
        ParamUnit::Hz => format!("{v:.2} Hz"),
        ParamUnit::Ms => format!("{v:.2} ms"),
        ParamUnit::Percent => format!("{v:.1}%"),
        ParamUnit::Ratio => format!("{v:.2}:1"),
        ParamUnit::Pan if v == 0. => "Center".into(),
        ParamUnit::Pan => {
            let percent = v.abs() * 100.;
            let digits = usize::from((percent.round() - percent).abs() > 0.0001);
            format!("{percent:.digits$}% {}", if v < 0. { "L" } else { "R" })
        }
        ParamUnit::None => format!("{v:.3}"),
    }
}

#[cfg(feature = "workspace-experimental")]
const SHAPER_TRANSFER_PREFIX: &str = "fx-shaper-transfer-";

#[cfg(feature = "workspace-experimental")]
const SHAPER_TRANSFER_SEGMENTS: usize = 128;

#[cfg(feature = "workspace-experimental")]
fn shaper_transfer_key(device: DeviceId) -> String {
    format!("{SHAPER_TRANSFER_PREFIX}{device}")
}

/// Static analytical Shaper transfer for the tall pedal display. Calls the
/// trusted `rizz_dsp::shaper::transfer` curve and applies only the documented
/// memoryless drive, zero-input offset, output gain and mix stages.
/// Oversampling anti-alias FIRs, the 10 Hz DC blocker, 120-sample latency and
/// 20 ms parameter smoothing are deliberately omitted and disclosed by the
/// view. It reflects the stored parameter targets, not automation/modulation
/// or in-flight ramps. Coordinates clamp to the ±1 display range. No measured
/// dataset is fabricated.
#[cfg(feature = "workspace-experimental")]
fn shaper_transfer_model(
    device: DeviceId,
    params: &rizz_core::ParamValues,
    revision: u64,
) -> crate::workspace_ui::transfer::TransferModel {
    use crate::workspace_ui::transfer::{TransferMode, TransferModel};
    let descs = rizz_dsp::builtin_params(BuiltinKind::Shaper);
    let curve_desc = find_desc(descs, "curve");
    let curve = curve_desc.clamp(params.get("curve").unwrap_or(curve_desc.default));
    let curve = (curve.round() as usize).min(curve_desc.choices.len().saturating_sub(1));
    let read = |key: &str| {
        let desc = find_desc(descs, key);
        desc.clamp(params.get(key).unwrap_or(desc.default))
    };
    let drive = f64::from(rizz_dsp::db_to_lin(read("drive_db")));
    let bias = f64::from(read("bias"));
    let output = f64::from(rizz_dsp::db_to_lin(read("output_db")));
    let mix = f64::from(read("mix") * 0.01);
    let offset = if curve == 3 { bias.tanh() } else { 0.0 };
    let analytical = (0..=SHAPER_TRANSFER_SEGMENTS)
        .map(|i| {
            let x = -1.0 + 2.0 * i as f32 / SHAPER_TRANSFER_SEGMENTS as f32;
            let wet = rizz_dsp::shaper::transfer(curve, drive * f64::from(x), bias) - offset;
            let y = f64::from(x) * (1.0 - mix) + wet * output * mix;
            (x, y.clamp(-1.0, 1.0) as f32)
        })
        .collect();
    TransferModel {
        key: shaper_transfer_key(device),
        mode: TransferMode::Analytical,
        analytical,
        measured: Vec::new(),
        revision,
    }
}

#[cfg(feature = "workspace-experimental")]
impl crate::workspace_ui::transfer::TransferHost for Studio {
    fn transfer_ui(&self) -> &crate::workspace_ui::transfer::TransferUi {
        &self.fx.transfer_ui
    }

    fn transfer_ui_mut(&mut self) -> &mut crate::workspace_ui::transfer::TransferUi {
        &mut self.fx.transfer_ui
    }

    fn transfer_model(&self, key: &str) -> Option<crate::workspace_ui::transfer::TransferModel> {
        let device = key
            .strip_prefix(SHAPER_TRANSFER_PREFIX)?
            .parse::<DeviceId>()
            .ok()?;
        let doc = self.song.doc();
        let slot = doc
            .tracks()
            .iter()
            .flat_map(|track| track.devices().iter())
            .chain(doc.master().devices().iter())
            .find(|slot| {
                slot.id() == device
                    && matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Shaper))
            })?;
        Some(shaper_transfer_model(
            device,
            slot.params(),
            self.song.ctl.document_revision(),
        ))
    }

    fn emit_transfer(&mut self, _intent: crate::workspace_ui::transfer::TransferIntent) {
        // Only the static analytical curve is supplied. There is no measured-
        // experiment provider, so the reducer refuses every mode change and
        // there is no host-side mode state to update.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "workspace-experimental")]
    use crate::workspace_ui::multiband::{Crossover, MultibandHost};
    use rune::{Cx, Env, Key, KeyEvent, Mods, PhysicalInput, Runtime};
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn compact_external_card_mounts_only_the_open_device_panel() -> anyhow::Result<()> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::score::Score::load(&path, true)?);
        s.page = crate::Page::Arrange;
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        let before = s.song.doc().clone();
        static IDS: std::sync::LazyLock<(DeviceId, rizz_core::PluginInstanceId)> =
            std::sync::LazyLock::new(|| (DeviceId::new(), rizz_core::PluginInstanceId::new()));
        let (id, instance) = *IDS;
        let panel = format!("fx-external-{instance}");
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| {
                let (id, instance) = *IDS;
                let slots = [Arc::new(DeviceSlot::new(
                    id,
                    DeviceKind::Clap {
                        instance,
                        plugin_id: "org.example.offline".into(),
                        plugin_name: "Offline effect".into(),
                        state: None,
                    },
                ))];
                let rack = Rack {
                    t: Direction::Precision.tokens(),
                    target: DeviceTarget::Track(s.song.doc().tracks()[0].id()),
                    slots: &slots,
                    index: 0,
                    locked: false,
                    full_page: false,
                    compact: true,
                    forge: false,
                };
                let (board, library) = compact_columns(800., true);
                rack.details(s, 800. - board - library - 52., 240.)
            },
            (800., 240.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        assert!(rect(&rt, &panel).unwrap()[2] >= 310.);
        assert!(rt.find("plugin-param-status").is_none());
        rt.click(&format!("fx-card-{id}"));
        rt.frame(0.016);
        assert!(rt.find(&panel).is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(compact_columns(1100., true), compact_columns(1100., false));
        Ok(())
    }

    #[test]
    fn bottom_cards_follow_chain_order_and_share_one_inspector() -> anyhow::Result<()> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::score::Score::load(&path, true)?);
        s.page = crate::Page::Arrange;
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| view(s, 1100., 430.),
            (1100., 430.),
            Env::new(true, 1.),
        );
        rt.click("fx-next-track");
        rt.click("fx-add-filter");
        rt.click("fx-add-gain_pan");
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let slots = before.tracks()[1].devices();
        let first = format!("fx-card-{}", slots[0].id());
        let second = format!("fx-card-{}", slots[1].id());
        assert!(rect(&rt, &first).unwrap()[1] < rect(&rt, &second).unwrap()[1]);
        rt.click(&second);
        rt.frame(0.016);
        assert!(rt.find("fx-bypass").is_none());
        assert!(rt.find("fx-board-strip").is_some());
        rt.click(&first);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.find("fx-param-freq_hz").is_some());
        rt.click("fx-bypass");
        let slots = rt.state.song.doc().tracks()[1].devices();
        assert!(!slots[0].enabled() && slots[1].enabled());
        rt.click("fx-master");
        rt.frame(0.016);
        assert!(rt.find("fx-card-list").is_none());
        Ok(())
    }

    #[test]
    fn track_and_master_edits_and_live_drag_history() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = crate::score::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(score),
            |s, _: &mut Cx<Studio>| view(s, 1100., 430.),
            (1100., 430.),
            Env::new(true, 1.),
        );
        rt.click("fx-next-track");
        rt.click("fx-add-filter");
        let before = rt.state.song.doc().clone();
        assert_eq!(before.tracks()[1].devices().len(), 1);
        let (x, y) = rt.find("fx-param-freq_hz").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30., y);
        rt.frame(0.016);
        assert!(!Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30., y);
        rt.pointer_up(x + 30., y);
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 2);
        rt.click("fx-add-gain_pan");
        rt.click("fx-up");
        rt.click("fx-bypass");
        let first = &rt.state.song.doc().tracks()[1].devices()[0];
        assert_eq!(first.kind(), &DeviceKind::Builtin(BuiltinKind::GainPan));
        assert!(!first.enabled());
        rt.click("fx-master");
        rt.click("fx-add-limiter");
        rt.click("fx-track");
        rt.click("fx-remove");
        assert_eq!(rt.state.song.doc().master().devices().len(), 1);
        assert_eq!(rt.state.song.doc().tracks()[1].devices().len(), 1);
        Ok(())
    }
    fn large_test_view(s: &Studio, _: &mut Cx<Studio>) -> El {
        view(s, 1100., 760.)
    }

    fn test_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = crate::score::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(score),
            large_test_view,
            (1100., 760.),
            Env::new(true, 1.),
        ))
    }

    #[test]
    fn pedal_value_contrast_and_slope_units() {
        for kind in rizz_dsp::available_builtins() {
            let colors = pedal_colors(kind);
            for active in [true, false] {
                let contrast = (colors.readout(active).luminance() + 0.05)
                    / (colors.light().luminance() + 0.05);
                assert!(contrast >= 4.5, "{kind:?} active={active}: {contrast}");
            }
        }
        let slope = find_desc(rizz_dsp::builtin_params(BuiltinKind::Filter), "slope");
        assert_eq!(display(slope, 0.), "12 dB/oct");
        assert_eq!(display(slope, 1.), "24 dB/oct");
    }

    fn compact_test_view(s: &Studio, _: &mut Cx<Studio>) -> El {
        view(s, 1440., 240.)
    }

    fn compact_test_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = crate::score::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(score),
            compact_test_view,
            (1440., 240.),
            Env::new(true, 1.),
        ))
    }

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn forge_fixture() -> anyhow::Result<(Fixture, Studio)> {
        let dir =
            Fixture(std::env::temp_dir().join(format!("fx-forge-{}", rizz_core::ProjectId::new())));
        fs::create_dir(&dir.0)?;
        let path = crate::Controller::create(&dir.0.join("Song.rizz"))?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        s.song.ctl.append_midi(track)?;
        let clip = s.song.doc().tracks()[0].clips()[0].clone();
        s.song.ctl.add_note(&clip, 0, 36, 96)?;
        s.song.reindex();
        s.select_track(0);
        Ok((dir, s))
    }

    fn disabled_forge(rt: &mut Runtime<Studio>, label: &str, step: &str) {
        rt.invalidate();
        rt.frame(0.016);
        let face = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("fx-forge"))
            .unwrap();
        assert!(face.disabled);
        assert_eq!(face.label.as_deref(), Some(label));
        assert!(face.help.as_deref().unwrap().contains(step));
        let before = rt.state.song.doc().clone();
        let open = rt.state.forge.open;
        let (x, y) = rt.find("fx-forge").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(rt.state.forge.open, open);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(!rt.state.song.ctl.forge_edit_active());
    }

    #[test]
    fn forge_guidance_follows_real_synth_lock_undo_and_browser_assignment() -> anyhow::Result<()> {
        let (_dir, s) = forge_fixture()?;
        let mut rt = Runtime::new(s, large_test_view, (1100., 760.), Env::new(true, 1.));
        let before = rt.state.song.doc().clone();
        let track = &before.tracks()[0];
        let clip = &track.clips()[0];
        assert_eq!(crate::Controller::midi_grid(clip)?.notes[0].key, 36);
        assert!(source(&rt.state) == Source::Synth);
        disabled_forge(&mut rt, "No Forge · Browser → Forge", "Apply to track");
        rt.state.song.ctl.set_track_locked(track.id(), true)?;
        assert!(source(&rt.state) == Source::Locked);
        disabled_forge(&mut rt, "No Forge · add via Tracks", "+ Forge instrument");
        assert!(rt.state.song.ctl.undo()?);
        assert!(source(&rt.state) == Source::Synth);
        disabled_forge(&mut rt, "No Forge · Browser → Forge", "Apply to track");
        crate::browser_forge::apply(&mut rt.state, "Ballast", 0);
        rt.invalidate();
        rt.frame(0.016);
        let assigned = rt.state.song.doc().clone();
        assert!(source(&rt.state) == Source::Forge);
        assert!(Arc::ptr_eq(clip, &assigned.tracks()[0].clips()[0]));
        assert_eq!(before.media(), assigned.media());
        assert!(rt.find("forge-edit").is_some());
        let late_press = forge_button::toggle_for(&rt.state);
        rt.click("fx-forge");
        rt.frame(0.016);
        assert!(rt.find("forge-edit").is_none());
        assert!(Arc::ptr_eq(&assigned, rt.state.song.doc()));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(source(&rt.state) == Source::Synth);
        late_press(&mut rt.state);
        assert!(
            !rt.state.forge.open,
            "old button survived a document change"
        );
        Ok(())
    }

    #[test]
    fn forge_audio_and_master_never_suggest_midi_assignment() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        disabled_forge(&mut rt, "No Forge · add via Tracks", "+ Forge instrument");
        rt.click("fx-master");
        disabled_forge(&mut rt, "Forge needs a track", "instead of Master");
        Ok(())
    }

    #[test]
    fn unavailable_drum_recipes_still_identify_the_rack() -> anyhow::Result<()> {
        let (_dir, mut s) = forge_fixture()?;
        let id = s.song.ctl.add_drum_track()?;
        s.song.reindex();
        s.select_clip(1, 0);
        assert!(source(&s) == Source::Drums);
        let clip = &s.song.doc().tracks()[1].clips()[0];
        assert_eq!(clip.id(), id);
        let fields: serde_json::Value =
            serde_json::from_str(clip.passthrough().as_json().unwrap())?;
        for (key, value, hint) in [
            ("locked", serde_json::json!(true), "Unlock"),
            ("org.rizzdaw.locked", serde_json::json!(true), "Unlock"),
            ("org.rizzdaw.link", serde_json::json!("pair"), "Unlink"),
            (
                "org.rizzdaw.rack",
                serde_json::json!({"version":999}),
                "Unsupported",
            ),
        ] {
            let mut metadata = fields.clone();
            metadata[key] = value;
            let changed = (**clip)
                .clone()
                .with_passthrough(rizz_core::Passthrough::from_json(metadata.to_string()));
            assert!(
                matches!(drum_source(&changed, || false), Some(Source::UnavailableDrums(reason)) if reason.contains(hint)),
                "{key}"
            );
        }
        assert!(drum_source(&s.song.doc().tracks()[0].clips()[0], || true).is_none());
        Ok(())
    }

    #[cfg(all(feature = "manifold-experimental", feature = "workspace-experimental"))]
    #[test]
    fn strings_devices_shortcut_opens_the_selected_part_and_respects_master() -> anyhow::Result<()>
    {
        let (_dir, mut s) = forge_fixture()?;
        crate::native_part::capture_strings(&mut s);
        s.layout = Default::default();
        s.switch(crate::Page::Devices);
        let selected = s.track;
        let before = s.song.doc().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, cx| {
                if crate::workspace::active(s) {
                    let p = crate::Palette::new(s.style, 1280., 720., 1.);
                    crate::workspace::view(s, cx, &p, 1100., 360.)
                } else {
                    large_test_view(s, cx)
                }
            },
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("fx-forge")
                    && e.label.as_deref() == Some("Open Strings")
                    && !e.disabled)
        );
        rt.click("fx-master");
        disabled_forge(&mut rt, "Forge needs a track", "instead of Master");
        rt.click("fx-track");
        rt.frame(0.016);
        rt.click("fx-forge");
        rt.settle_all();
        rt.frame(0.016);
        assert!(crate::workspace::mounted(
            &rt.state,
            crate::workspace::Panel::Strings
        ));
        assert!(rt.find("strings-workspace").is_some());
        assert_eq!(rt.presented_focus_key(), Some("wui-tab-strings"));
        assert_eq!(rt.state.track, selected);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn forge_in_compose_does_not_claim_the_instrument_is_missing() -> anyhow::Result<()> {
        let (_dir, mut s) = forge_fixture()?;
        let id = s.song.doc().tracks()[0].id();
        s.song.ctl.assign_live_preset(id, "Ballast")?;
        s.page = crate::Page::Arrange;
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Editor;
        s.layout.float_editor = false;
        crate::workspace::open(&mut s);
        assert!(crate::workspace::mounted(
            &s,
            crate::workspace::Panel::Forge
        ));
        let mut rt = Runtime::new(s, compact_test_view, (1440., 240.), Env::new(true, 1.));
        disabled_forge(&mut rt, "Forge in Compose", "separate Forge panel");
        assert!(rt.find("forge-edit").is_none());
        rt.state.layout.bottom_open = false;
        rt.invalidate();
        rt.frame(0.016);
        assert!(rt.find("forge-edit").is_some());
        Ok(())
    }

    fn copy_afterglow(dir: &std::path::Path) -> anyhow::Result<PathBuf> {
        let example =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
        for file in [
            "Afterglow.rizz.json",
            "break.wav",
            "sub.wav",
            "chords.wav",
            "glass.wav",
        ] {
            fs::copy(example.join(file), dir.join(file))?;
        }
        Ok(dir.join("Afterglow.rizz.json"))
    }

    fn modulated_test_runtime() -> anyhow::Result<(Fixture, Runtime<Studio>, DeviceId)> {
        let dir = std::env::temp_dir().join(format!("fx-mod-{}", rizz_core::ProjectId::new()));
        fs::create_dir(&dir)?;
        let path = copy_afterglow(&dir)?;
        let mut file: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        let device = DeviceId::new();
        file["project"]["tracks"][1]["devices"] = serde_json::json!([{
            "type": "builtin.compressor",
            "enabled": true,
            "id": device.to_string(),
        }]);
        file["project"]["tracks"][1][rizz_engine::modulators::KEY] = serde_json::json!({
            "version": 1,
            "modulators": [{
                "slot": 0,
                "source": {
                    "type": "lfo",
                    "sync": "1/4",
                    "retrigger": "transport",
                    "shape": "sine"
                },
                "targets": [{
                    "device": device.to_string(),
                    "param": "threshold_db",
                    "depth": 0.25,
                    "polarity": "bipolar"
                }, {
                    "device": device.to_string(),
                    "param": "detector",
                    "depth": 0.5,
                    "polarity": "unipolar"
                }]
            }, {
                "slot": 1,
                "source": {
                    "type": "lfo",
                    "sync": "1/8",
                    "retrigger": "transport",
                    "shape": "triangle"
                },
                "targets": [{
                    "device": device.to_string(),
                    "param": "threshold_db",
                    "depth": 0.15,
                    "polarity": "unipolar"
                }]
            }]
        });
        fs::write(&path, serde_json::to_vec(&file)?)?;
        let score = crate::score::Score::load(&path, true)?;
        let rt = Runtime::new(
            Studio::new(score),
            large_test_view,
            (1100., 760.),
            Env::new(true, 1.),
        );
        Ok((Fixture(dir), rt, device))
    }

    pub(super) fn a11y_node_by_key<'a>(
        node: &'a serde_json::Value,
        key: &str,
    ) -> Option<&'a serde_json::Value> {
        if node["key"].as_str() == Some(key) {
            return Some(node);
        }
        node["children"]
            .as_array()?
            .iter()
            .find_map(|child| a11y_node_by_key(child, key))
    }

    fn rect(rt: &Runtime<Studio>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .map(|element| element.rect)
    }

    fn control_rect(rt: &Runtime<Studio>, key: &str) -> Option<[f32; 4]> {
        // `fx-param-*` is the interactive face. Its wrapper owns the label and
        // readout too, which is what compact-mode clipping checks must measure.
        for prefix in ["fx-knob", "fx-toggle", "fx-choice-strip", "fx-micro"] {
            if let Some(rect) = rect(rt, &format!("{prefix}-{key}")) {
                return Some(rect);
            }
        }
        rect(rt, &format!("fx-param-{key}"))
    }

    fn assert_inside_compact_content(pedal: [f32; 4], control: [f32; 4], key: &str) {
        let tolerance = 0.75;
        // Compact chrome is padding 8, header 30, footer 34 and column gaps 3.
        // Advanced compact layouts may omit controls, but what they show must
        // not slide underneath the header or footer.
        let top = pedal[1] + 8.0 + 30.0 + 3.0;
        let bottom = pedal[1] + pedal[3] - 8.0 - 34.0 - 3.0;
        assert!(
            control[0] >= pedal[0] - tolerance
                && control[0] + control[2] <= pedal[0] + pedal[2] + tolerance
                && control[1] >= top - tolerance
                && control[1] + control[3] <= bottom + tolerance,
            "{key} rect {control:?} escapes compact content x {:?} y {top}..{bottom}",
            (pedal[0], pedal[0] + pedal[2])
        );
    }

    fn value(rt: &Runtime<Studio>, key: &str) -> f32 {
        let slot = &rt.state.song.doc().tracks()[1].devices()[0];
        let DeviceKind::Builtin(kind) = slot.kind() else {
            panic!("test device should be built in")
        };
        let desc = rizz_dsp::builtin_params(*kind)
            .iter()
            .copied()
            .find(|d| d.key == key)
            .unwrap();
        slot.params().get(key).unwrap_or(desc.default)
    }

    fn key_press(rt: &mut Runtime<Studio>, key: Key, shift: bool) {
        let ev = KeyEvent {
            key,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        };
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
    }

    fn double_press(rt: &mut Runtime<Studio>, x: f32, y: f32) {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }

    fn devices_window(width: f32, height: f32) -> anyhow::Result<Runtime<Studio>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = crate::score::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(score),
            crate::view,
            (width, height),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.update(|s, _| s.switch(crate::Page::Devices));
        rt.frame(0.016);
        Ok(rt)
    }

    #[test]
    fn compact_library_wheel_and_keyboard_reach_last_row_and_return_focus() -> anyhow::Result<()> {
        let (dir, mut s) = forge_fixture()?;
        s.paths.local = dir.0.join("profile");
        s.ui_zoom = 1.;
        s.layout.bottom_open = false;
        let size = (1024., 576.);
        let spec = crate::AppSpec::without_init("Studio", size, crate::view);
        let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        let settle = |rt: &mut Runtime<Studio>| {
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
        };
        settle(&mut rt);
        // The first shortcut opens the dock without stealing Arrange focus;
        // the second zooms it and hands the keyboard to the active chain.
        let devices = KeyEvent {
            key: Key::Command('3'),
            mods: Mods::CMD
                | if cfg!(target_os = "macos") {
                    Mods::LOGO
                } else {
                    Mods::CTRL
                },
        };
        for expected in ["arrangement", "fx-track"] {
            rt.key(devices.clone());
            rt.key_up(devices.clone());
            settle(&mut rt);
            assert_eq!(rt.presented_focus_key(), Some(expected));
        }
        assert!(rt.state.page == crate::Page::Devices);
        let before = rt.state.song.doc().clone();
        let history = rt.state.song.ctl.undo_stack().undo_len();
        let master = rect(&rt, "fx-master").unwrap();
        let viewport = rect(&rt, LIBRARY_SCROLL).unwrap();
        let hint = rect(&rt, "fx-library-scroll-hint").unwrap();
        assert!(hint[0] + hint[2] <= viewport[0] + viewport[2]);
        assert!(hint[1] + hint[3] <= viewport[1]);
        assert!(viewport[1] + viewport[3] <= 576. - 27.);
        let check_tile = |rt: &mut Runtime<Studio>, key: &str| {
            let tile = rt
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap();
            let [x, y, w, h] = tile.rect;
            assert!(w > 0. && h > 0. && tile.visible[2] >= w - 0.5 && tile.visible[3] >= h - 0.5);
            assert!(y >= viewport[1] - 0.5 && y + h <= viewport[1] + viewport[3] + 0.5);
            let hit =
                rt.element_at_with(x + w / 2., y + h / 2., rune::Pick::new().interactive(true));
            assert_eq!(hit.unwrap().key(), Some(key));
        };
        let first = "fx-add-gain_pan";
        let last = "fx-add-formant";
        assert!(rect(&rt, last).unwrap()[1] >= viewport[1] + viewport[3]);
        check_tile(&mut rt, first);
        let (x, y) = rt.find(first).unwrap();
        rt.pointer_move(x, y);
        rt.wheel(x, y, -300.);
        settle(&mut rt);
        check_tile(&mut rt, "fx-add-transient");
        check_tile(&mut rt, last);
        assert_eq!(rect(&rt, "fx-master"), Some(master));

        // Tab into the library while the wheel has left the first tile off-screen.
        for _ in 0..12 {
            key_press(&mut rt, Key::Tab, false);
            if rt.presented_focus_key() == Some(first) {
                break;
            }
        }
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(first));
        check_tile(&mut rt, first);
        for (key, tile) in [
            (Key::End, last),
            (Key::Up, "fx-add-freq_shift"),
            (Key::Down, last),
            (Key::Left, "fx-add-transient"),
            (Key::Tab, last),
        ] {
            key_press(&mut rt, key, false);
            settle(&mut rt);
            assert_eq!(rt.presented_focus_key(), Some(tile));
            check_tile(&mut rt, tile);
        }
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        key_press(&mut rt, Key::Enter, false);
        settle(&mut rt);
        let slots = rt.state.song.doc().tracks()[0].devices();
        assert_eq!(slots.len(), 1, "{}", rt.state.notice);
        assert_eq!(slots[0].kind(), &DeviceKind::Builtin(BuiltinKind::Formant));
        assert_eq!(rt.state.fx.device, Some(slots[0].id()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        assert!(rt.state.song.doc().master().devices().is_empty());
        assert_eq!(rt.presented_focus_key(), Some(last));
        check_tile(&mut rt, last);
        key_press(&mut rt, Key::Tab, false);
        settle(&mut rt);
        assert!(
            rt.presented_focus_key()
                .is_some_and(|k| !k.starts_with("fx-add-"))
        );
        key_press(&mut rt, Key::Tab, true);
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(last));
        check_tile(&mut rt, last);
        key_press(&mut rt, Key::Home, false);
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(first));
        check_tile(&mut rt, first);
        Ok(())
    }

    #[test]
    fn chrome_title_and_hint_never_overlap_at_small_widths() -> anyhow::Result<()> {
        // 1024x700 is the small-laptop floor this page still serves: the hint
        // cannot fit beside the title and must drop rather than overlap it.
        let mut rt = devices_window(1024., 700.)?;
        rt.click("fx-add-reverb");
        rt.frame(0.016);
        let title = rect(&rt, "fx-title").expect("title mounts at 1024");
        assert!(
            rect(&rt, "fx-hint").is_none(),
            "hint must drop at 1024 rather than overlap the title"
        );
        assert!(
            title[0] + title[2] <= 1024.0 - 14.0 + 0.75,
            "title {title:?} escapes the window"
        );
        // The empty-chain hint and the populated flow share the same lane.
        let mut rt = devices_window(1280., 720.)?;
        rt.click("fx-next-track");
        rt.frame(0.016);
        let title = rect(&rt, "fx-title").expect("title mounts at 1280");
        let hint = rect(&rt, "fx-hint").expect("hint mounts at 1280");
        assert!(
            title[0] + title[2] <= hint[0] + 0.75,
            "title {title:?} overlaps hint {hint:?}"
        );
        assert!(
            hint[0] + hint[2] <= 1280.0 + 0.75,
            "hint {hint:?} escapes the window"
        );
        rt.click("fx-add-reverb");
        rt.frame(0.016);
        assert!(rect(&rt, "fx-hint").is_none());
        let flow = rect(&rt, "fx-flow").expect("flow replaces the hint");
        let title = rect(&rt, "fx-title").unwrap();
        assert!(title[0] + title[2] <= flow[0] && flow[0] + flow[2] <= 1280.);
        // A longest-case track name elides inside its zone instead of
        // colliding with the hint — 1100 is where the hint reserve starts
        // biting, so the elision path is exercised there.
        for (w, h) in [(1024., 700.), (1100., 720.), (1280., 720.)] {
            let mut rt = devices_window(w, h)?;
            rt.update(|s, _| {
                if let Some(track) = s.song.doc().tracks().first().map(|t| t.id()) {
                    s.run(|c| {
                        c.rename_track(track, "A much longer name than any chrome row")
                            .map(drop)
                    });
                }
            });
            rt.frame(0.016);
            let title = rect(&rt, "fx-title").expect("long title still mounts");
            if let Some(hint) = rect(&rt, "fx-hint") {
                assert!(
                    title[0] + title[2] <= hint[0] + 0.75,
                    "long title {title:?} overlaps hint {hint:?} at {w}x{h}"
                );
            }
            assert!(
                title[0] + title[2] <= w - 14.0 + 0.75,
                "long title {title:?} escapes the window at {w}x{h}"
            );
        }
        Ok(())
    }

    #[test]
    fn flow_separates_out_and_reveals_the_inspected_duplicate_after_reorder() -> anyhow::Result<()>
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut rt = Runtime::new(
            Studio::new(crate::score::Score::load(&path, true)?),
            |s, _: &mut Cx<Studio>| view(s, 1024., 430.),
            (1024., 430.),
            Env::new(true, 1.),
        );
        rt.click("fx-next-track");
        rt.click("fx-add-filter");
        rt.click("fx-add-filter");
        rt.frame(0.016);
        let inspected = rt.state.song.doc().tracks()[1].devices()[1].id();
        let current = rect(&rt, "fx-current").unwrap();
        let out = rect(&rt, "fx-after").unwrap();
        assert!(current[0] + current[2] + 16. <= out[0]);
        assert!(out[2] > 0. && out[0] + out[2] <= 1024. - 14. + 0.75);
        rt.click("fx-up");
        rt.click("fx-bypass");
        rt.frame(0.016);
        let doc = rt.state.song.doc().clone();
        assert_eq!(doc.tracks()[1].devices()[0].id(), inspected);
        assert!(rt.elements().into_iter().any(|e| {
            e.key.as_deref() == Some("fx-current")
                && e.label
                    .as_deref()
                    .is_some_and(|l| l.contains("insert 1 of 2, bypassed"))
        }));
        rt.click("fx-current");
        rt.frame(0.016);
        let node = format!("board-node-{inspected}");
        assert_eq!(rt.presented_focus_key(), Some(node.as_str()));
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        rt.click("fx-master");
        assert!(rect(&rt, "fx-current").is_none());
        Ok(())
    }

    #[test]
    fn board_empty_hint_stays_inside_the_column_at_1024() -> anyhow::Result<()> {
        let rt = devices_window(1024., 700.)?;
        let board = rect(&rt, "fx-board").expect("board mounts");
        let hint = rect(&rt, "board-empty-hint").expect("empty hint mounts");
        assert!(
            hint[0] >= board[0] - 0.75 && hint[0] + hint[2] <= board[0] + board[2] + 0.75,
            "empty hint {hint:?} spills outside board {board:?}"
        );
        Ok(())
    }

    #[test]
    fn reverb_pedal_labels_and_footer_stay_inside_across_widths() -> anyhow::Result<()> {
        // Devices + Reverb with the Add-to-chain library mounted: the pedal's
        // control columns and footer chrome must stay inside the enclosure at
        // the small floor and both canonical capture sizes.
        for (w, h) in [(1024., 700.), (1280., 720.), (1920., 1080.)] {
            let mut rt = devices_window(w, h)?;
            rt.click("fx-add-reverb");
            rt.frame(0.016);
            let pedal = rect(&rt, "fx-pedal-builtin.reverb")
                .unwrap_or_else(|| panic!("reverb pedal mounts at {w}x{h}"));
            for key in [
                "mode",
                "predelay_ms",
                "decay_ms",
                "size",
                "damping",
                "width",
                "mix",
            ] {
                let control =
                    control_rect(&rt, key).unwrap_or_else(|| panic!("{key} mounts at {w}x{h}"));
                let tolerance = 0.75;
                assert!(
                    control[0] >= pedal[0] - tolerance
                        && control[0] + control[2] <= pedal[0] + pedal[2] + tolerance
                        && control[1] >= pedal[1] - tolerance
                        && control[1] + control[3] <= pedal[1] + pedal[3] + tolerance,
                    "{key} rect {control:?} escapes pedal {pedal:?} at {w}x{h}"
                );
            }
            let switch =
                rect(&rt, "fx-bypass").unwrap_or_else(|| panic!("switch mounts at {w}x{h}"));
            assert!(
                switch[0] >= pedal[0] - 0.75
                    && switch[0] + switch[2] <= pedal[0] + pedal[2] + 0.75
                    && switch[1] >= pedal[1]
                    && switch[1] + switch[3] <= pedal[1] + 52.75,
                "bypass switch {switch:?} escapes pedal header {pedal:?} at {w}x{h}"
            );
            // The library keeps its two-column grid inside the window.
            let add =
                rect(&rt, "fx-add-reverb").unwrap_or_else(|| panic!("library mounts at {w}x{h}"));
            assert!(
                add[0] + add[2] <= w + 0.75 && add[1] + add[3] <= h + 0.75,
                "add-to-chain {add:?} escapes the window at {w}x{h}"
            );
        }
        Ok(())
    }

    #[test]
    fn mounted_rotary_crossover() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-gain_pan");
        let pos = |rt: &Runtime<Studio>| (value(rt, "pan") + 1.) / 2.;
        let (x, y) = rt.find("fx-param-pan").unwrap();
        let base = pos(&rt);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert_eq!(pos(&rt), base);
        rt.pointer_move(x + 20., y + 19.);
        rt.frame(0.016);
        let before = pos(&rt);
        rt.pointer_move(x + 20., y + 20.);
        rt.frame(0.016);
        let after = pos(&rt);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(pos(&rt), base);
        assert!(
            (before - after).abs() < 1e-6,
            "FX {base} → {before} → {after}"
        );
        assert!((before - base - 20. / 180.).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn knob_drag_direction_fine_shift_double_click_and_keyboard() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-saturation");
        let desc = rizz_dsp::builtin_params(BuiltinKind::Saturation)
            .iter()
            .copied()
            .find(|d| d.key == "drive_db")
            .unwrap();
        let (x, y) = rt.find("fx-param-drive_db").unwrap();
        let default = desc.default;
        assert!((value(&rt, "drive_db") - default).abs() < 0.001);

        // Upward travel increases the value, matching the knob's pointer direction.
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 44.);
        rt.frame(0.016);
        rt.pointer_up(x, y - 44.);
        rt.frame(0.016);
        let coarse_delta = value(&rt, "drive_db") - default;
        assert!(coarse_delta > 0.2, "coarse delta {coarse_delta}");

        // A double press restores the descriptor default as one explicit edit.
        double_press(&mut rt, x, y);
        assert!((value(&rt, "drive_db") - default).abs() < 0.001);

        // The same physical travel with Shift held is the fine adjustment.
        rt.physical_input(PhysicalInput::Modifiers(Mods {
            shift: true,
            ..Mods::default()
        }));
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 44.);
        rt.frame(0.016);
        rt.pointer_up(x, y - 44.);
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        rt.frame(0.016);
        let fine_delta = value(&rt, "drive_db") - default;
        assert!(fine_delta > 0.01, "fine delta {fine_delta}");
        assert!(
            fine_delta < coarse_delta * 0.2,
            "fine {fine_delta} coarse {coarse_delta}"
        );

        // Reset again, then verify focused keyboard stepping uses the shared
        // slider accessibility path.
        double_press(&mut rt, x, y);
        rt.focus_by_role("slider", "Drive");
        let before = value(&rt, "drive_db");
        key_press(&mut rt, Key::Right, false);
        assert!(value(&rt, "drive_db") > before);
        key_press(&mut rt, Key::Left, false);
        assert!((value(&rt, "drive_db") - before).abs() < 0.001);

        // One upward wheel tick over the knob is one coarse step upward.
        rt.wheel_xy(x, y, 0.0, -40.0);
        rt.frame(0.016);
        rt.wheel_event(
            rune::WheelEvent::new(0., 0.)
                .at(x, y)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(0.016);
        assert!(value(&rt, "drive_db") > before);

        // Boolean parameters expose a switch role but keep the same arrow-key
        // editing path as the continuous controls.
        rt.click("fx-remove");
        rt.click("fx-add-gain_pan");
        rt.focus_by_role("switch", "Invert L");
        assert!(value(&rt, "phase_invert_l") < 0.5);
        key_press(&mut rt, Key::Right, false);
        assert!(value(&rt, "phase_invert_l") >= 0.5);
        Ok(())
    }

    #[test]
    fn nl1_bespoke_pedals_render_and_hero_controls_edit() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        // The nl2-effects feature is enabled on the combined branch: the
        // former reserved wire identities are integrated devices and appear
        // in the insertion library.
        for integrated in ["fx-add-freq_shift", "fx-add-transient", "fx-add-formant"] {
            assert!(
                rt.find(integrated).is_some(),
                "{integrated} should be listed"
            );
        }
        let devices: Vec<(&str, BuiltinKind, &str, &str, Vec<&str>)> = vec![
            (
                "pump",
                BuiltinKind::Pump,
                "depth",
                "Depth",
                vec![
                    "curve",
                    "depth",
                    "offset",
                    "smoothing_ms",
                    "point_01",
                    "point_16",
                    "tension_01",
                    "tension_16",
                ],
            ),
            (
                "squash",
                BuiltinKind::Squash,
                "depth",
                "Depth",
                vec![
                    "depth",
                    "input_db",
                    "output_db",
                    "time",
                    "mix",
                    "low_hz",
                    "high_hz",
                    "low_down_threshold_db",
                    "low_down_ratio",
                    "low_up_threshold_db",
                    "low_up_ratio",
                    "low_gain_db",
                    "low_solo",
                    "low_bypass",
                    "key",
                ],
            ),
            (
                "auto_filter",
                BuiltinKind::AutoFilter,
                "cutoff_hz",
                "Cutoff",
                vec![
                    "mode",
                    "cutoff_hz",
                    "resonance",
                    "drive_db",
                    "vowel",
                    "lfo_shape",
                    "lfo_sync",
                    "lfo_rate_hz",
                    "lfo_depth",
                    "lfo_phase_deg",
                    "follower_amount",
                    "follower_attack_ms",
                    "follower_release_ms",
                    "mix",
                ],
            ),
            (
                "shaper",
                BuiltinKind::Shaper,
                "drive_db",
                "Drive",
                vec![
                    "curve",
                    "drive_db",
                    "bias",
                    "output_db",
                    "mix",
                    "oversample",
                ],
            ),
            (
                "crush",
                BuiltinKind::Crush,
                "bits",
                "Bits",
                vec!["bits", "rate_hz", "jitter", "anti_alias", "mix"],
            ),
        ];
        for (add, kind, hero_key, hero_name, expected) in devices {
            rt.click(&format!("fx-add-{add}"));
            let slot = rt.state.song.doc().tracks()[1].devices()[0].clone();
            assert_eq!(slot.kind(), &DeviceKind::Builtin(kind));
            assert!(
                rect(&rt, &format!("fx-pedal-{}", kind.type_str())).is_some(),
                "missing bespoke pedal enclosure for {kind:?}"
            );
            assert!(
                rt.find(&format!("fx-generic-scroll-{}", kind.type_str()))
                    .is_none(),
                "{kind:?} still uses the generic descriptor grid"
            );
            for key in expected {
                let control = format!("fx-param-{key}");
                assert!(rt.find(&control).is_some(), "missing {control} on {kind:?}");
            }
            rt.focus_by_role("slider", hero_name);
            let before = value(&rt, hero_key);
            key_press(&mut rt, Key::Left, false);
            assert!(
                value(&rt, hero_key) < before,
                "{kind:?} hero {hero_key} did not decrease"
            );
            key_press(&mut rt, Key::Right, false);
            assert!(
                (value(&rt, hero_key) - before).abs() < 0.001,
                "{kind:?} hero {hero_key} did not return"
            );
            rt.click("fx-remove");
        }
        assert!(rt.state.song.doc().tracks()[1].devices().is_empty());
        Ok(())
    }

    #[test]
    fn nl1_choice_strips_and_pump_micro_sliders_edit_correct_keys() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-pump");

        // The rate rail is one parameter control with direct division buttons.
        rt.click("fx-choice-curve-1");
        assert_eq!(value(&rt, "curve"), 1.0);
        rt.focus_by_role("slider", "Curve");
        key_press(&mut rt, Key::Right, false);
        assert_eq!(value(&rt, "curve"), 2.0);
        key_press(&mut rt, Key::Left, false);
        assert_eq!(value(&rt, "curve"), 1.0);

        // Custom-curve points and tensions are dense micro-sliders, but they
        // retain the shared keyboard editing path and write their own keys.
        rt.focus_by_role("slider", "Point 1");
        let point_before = value(&rt, "point_01");
        key_press(&mut rt, Key::Left, false);
        assert!(value(&rt, "point_01") < point_before);
        rt.focus_by_role("slider", "Tension 1");
        let tension_before = value(&rt, "tension_01");
        key_press(&mut rt, Key::Right, false);
        assert!(value(&rt, "tension_01") > tension_before);

        rt.click("fx-remove");
        rt.click("fx-add-shaper");
        rt.click("fx-choice-curve-6");
        assert_eq!(value(&rt, "curve"), 6.0);
        rt.click("fx-remove");
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    fn shaper_static_oracle(params: &rizz_core::ParamValues, x: f32) -> f32 {
        let descs = rizz_dsp::builtin_params(BuiltinKind::Shaper);
        let read = |key: &str| {
            let desc = descs
                .iter()
                .copied()
                .find(|d| d.key == key)
                .expect("shaper descriptor");
            desc.clamp(params.get(key).unwrap_or(desc.default))
        };
        let curve = read("curve").round() as usize;
        let drive = f64::from(rizz_dsp::db_to_lin(read("drive_db")));
        let bias = f64::from(read("bias"));
        let output = f64::from(rizz_dsp::db_to_lin(read("output_db")));
        let mix = f64::from(read("mix") * 0.01);
        let offset = if curve == 3 { bias.tanh() } else { 0.0 };
        let wet = rizz_dsp::shaper::transfer(curve, drive * f64::from(x), bias) - offset;
        let y = f64::from(x) * (1.0 - mix) + wet * output * mix;
        y.clamp(-1.0, 1.0) as f32
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn shaper_analytical_transfer_matches_trusted_processor_output() -> anyhow::Result<()> {
        use rizz_core::processor::{ParamBlock, Processor};
        let descs = rizz_dsp::builtin_params(BuiltinKind::Shaper);
        let index = |key: &str| {
            descs
                .iter()
                .position(|d| d.key == key)
                .expect("shaper descriptor")
        };
        let x = 0.25_f32;
        let cases = [
            (0.0, 6.0, 0.0, 0.0, 100.0),
            (1.0, 12.0, 0.0, -3.0, 100.0),
            (2.0, 18.0, 0.0, 0.0, 100.0),
            (3.0, 6.0, 0.6, 0.0, 100.0),
            (4.0, 0.0, 0.0, -6.0, 100.0),
            (5.0, 0.0, 0.0, 0.0, 100.0),
            (6.0, 6.0, 0.0, 0.0, 100.0),
            (2.0, 18.0, 0.0, 6.0, 50.0),
        ];
        let dc_pole = (-std::f64::consts::TAU * 10.0 / 48_000.0).exp();
        for (curve, drive_db, bias, output_db, mix) in cases {
            let values = rizz_core::ParamValues::new()
                .with("curve", curve)
                .with("drive_db", drive_db)
                .with("bias", bias)
                .with("output_db", output_db)
                .with("mix", mix)
                .with("oversample", 0.0);
            let model = shaper_transfer_model(DeviceId::new(), &values, 1);
            assert_eq!(model.analytical.len(), SHAPER_TRANSFER_SEGMENTS + 1);
            assert_eq!(model.analytical[0].0, -1.0);
            assert_eq!(model.analytical[SHAPER_TRANSFER_SEGMENTS].0, 1.0);
            assert!(model.analytical.iter().all(|&(xi, yi)| {
                (-1.0..=1.0).contains(&xi) && (-1.0..=1.0).contains(&yi)
            }));
            assert!(model.measured.is_empty());
            let (_, y) = model
                .analytical
                .iter()
                .copied()
                .find(|(xi, _)| (*xi - x).abs() < 1e-6)
                .expect("x = 0.25 is a sampled grid point");
            assert!((y - shaper_static_oracle(&values, x)).abs() <= 1e-6);

            let mut block = ParamBlock::from_descs(descs);
            block.set(index("curve"), curve);
            block.set(index("drive_db"), drive_db);
            block.set(index("bias"), bias);
            block.set(index("output_db"), output_db);
            block.set(index("mix"), mix);
            block.set(index("oversample"), 0.0);
            let mut processor = rizz_dsp::shaper::create();
            Processor::set_sample_rate(&mut *processor, 48_000, 512);
            let mut left = [0.0_f32; 256];
            let mut right = [0.0_f32; 256];
            left[0] = x;
            right[0] = x;
            Processor::process(&mut *processor, &mut left, &mut right, 256, &block);
            // The 1x path has exactly the documented 120-sample latency and
            // the first sample out of the 10 Hz DC blocker is pole-scaled.
            let dry = f64::from(x) * (1.0 - f64::from(mix * 0.01));
            let wet = f64::from(y) - dry;
            let expected = dry + dc_pole * wet;
            assert!(
                (f64::from(left[120]) - expected).abs() < 2e-5,
                "curve {curve} left: got {}, want {expected}",
                left[120]
            );
            assert_eq!(left, right, "stereo channels share the transfer");
            assert!(
                left[..120].iter().all(|&v| v == 0.0),
                "curve {curve} must not appear before the 120-sample latency"
            );
            assert!(
                left[120].abs() > 1e-4,
                "curve {curve} needs a measurable response"
            );
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn shaper_transfer_follows_live_device_parameters() -> anyhow::Result<()> {
        use crate::workspace_ui::transfer::{TransferHost, TransferMode};
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-shaper");
        rt.frame(0.016);
        let track = rt.state.song.doc().tracks()[1].id();
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let target = DeviceTarget::Track(track);
        let key = shaper_transfer_key(device);
        let curve_at = |rt: &Runtime<Studio>, x: f32| -> f32 {
            let model = rt
                .state
                .transfer_model(&key)
                .expect("shaper transfer model");
            assert_eq!(model.key, key);
            assert_eq!(model.mode, TransferMode::Analytical);
            assert!(
                model.measured.is_empty(),
                "measured must stay unsupplied"
            );
            assert_eq!(model.revision, rt.state.song.ctl.document_revision());
            model
                .analytical
                .iter()
                .copied()
                .find(|(xi, _)| (*xi - x).abs() < 1e-6)
                .expect("sample at x")
                .1
        };
        let x = 0.5_f32;
        let defaults = rt.state.song.doc().tracks()[1].devices()[0]
            .params()
            .clone();
        let initial = curve_at(&rt, x);
        assert!((initial - shaper_static_oracle(&defaults, x)).abs() <= 1e-6);
        let mut previous = initial;
        let mut previous_revision = rt.state.song.ctl.document_revision();
        for (param, value) in [
            ("curve", 2.0),
            ("drive_db", 24.0),
            ("output_db", -12.0),
            ("mix", 50.0),
            ("curve", 3.0),
            ("bias", 0.6),
        ] {
            rt.state
                .song
                .ctl
                .set_builtin_param(target, device, param, value)?;
            rt.frame(0.016);
            let revision = rt.state.song.ctl.document_revision();
            assert!(revision > previous_revision, "{param} revision");
            previous_revision = revision;
            let slot = rt.state.song.doc().tracks()[1].devices()[0].clone();
            let current = curve_at(&rt, x);
            assert!(
                (current - shaper_static_oracle(slot.params(), x)).abs() <= 1e-6,
                "{param} trusted oracle"
            );
            assert!(
                (current - previous).abs() > 1e-4,
                "{param} did not move the analytical curve: {previous} -> {current}"
            );
            previous = current;
        }
        // Oversampling is disclosed as omitted from the static analytical
        // map; changing it must not fake a curve change or measured data.
        let before = curve_at(&rt, x);
        rt.state
            .song
            .ctl
            .set_builtin_param(target, device, "oversample", 0.0)?;
        rt.frame(0.016);
        let after = curve_at(&rt, x);
        assert_eq!(after, before, "static curve omits oversampling filters");
        assert!(rt.state.transfer_model(&key).unwrap().measured.is_empty());
        assert!(rt
            .state
            .transfer_model("fx-shaper-transfer-not-a-device")
            .is_none());
        let missing = shaper_transfer_key(DeviceId::new());
        assert!(rt.state.transfer_model(&missing).is_none());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn tall_shaper_mounts_honest_analytical_transfer_and_fits_enclosure() -> anyhow::Result<()> {
        use crate::workspace_ui::transfer::{TransferHost, TransferMode};
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-shaper");
        rt.frame(0.016);
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let key = shaper_transfer_key(device);
        let root = format!("wui-tf-{key}");
        assert!(
            rect(&rt, &format!("{root}-canvas")).is_some(),
            "tall Shaper mounts the transfer canvas"
        );
        let switch_key = format!("{root}-switch");
        let label_key = format!("{root}-switch-label");
        let axes_key = format!("{root}-axes");
        let elements = rt.elements();
        let switch = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(switch_key.as_str()))
            .expect("mode switch");
        assert!(
            switch.disabled,
            "measured mode unavailable without real capture data"
        );
        let label = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(label_key.as_str()))
            .and_then(|e| e.text.clone())
            .expect("switch label");
        assert_eq!(label, "Static curve · no measurement");
        let caption = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(axes_key.as_str()))
            .expect("axes caption");
        assert_eq!(
            caption.text.as_deref(),
            Some("Input → Output · ±1 · diagonal = dry")
        );
        let axes = caption.help.clone().expect("analysis details");
        drop(elements);
        assert!(axes.starts_with("analytical (static) · input"));
        assert!(axes.contains("input −1..+1 × output −1..+1"));
        assert!(axes.contains("dry reference (y = x)"));
        assert!(axes.contains("display clamp ±1"));
        assert!(axes.contains(
            "omits oversampling FIR, DC blocker, latency, smoothing"
        ));
        assert!(!axes.contains("measured (experiment) ·"));
        let model = rt.state.transfer_model(&key).expect("host model");
        assert_eq!(model.mode, TransferMode::Analytical);
        assert!(model.measured.is_empty());
        // A disabled switch press neither edits the document nor emits.
        let before_doc = rt.state.song.doc().clone();
        let (x, y) = rt.find(&switch_key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before_doc, rt.state.song.doc()));
        assert_eq!(rt.state.fx.transfer_ui.gesture_seq, 0);
        assert!(rt.state.transfer_model(&key).is_some());

        // Tall enclosure: graph and every control stay inside the content box.
        let pedal = rect(&rt, "fx-pedal-builtin.shaper").expect("shaper pedal");
        let content_top = pedal[1] + 14.0 + 38.0 + 8.0;
        let content_bottom = pedal[1] + pedal[3] - 14.0 - 44.0 - 8.0;
        let content_left = pedal[0] + 14.0;
        let content_right = pedal[0] + pedal[2] - 14.0;
        let tolerance = 0.75;
        let canvas = rect(&rt, &format!("{root}-canvas")).expect("canvas rect");
        assert!(
            canvas[0] >= content_left - tolerance
                && canvas[0] + canvas[2] <= content_right + tolerance
                && canvas[1] >= content_top - tolerance
                && canvas[1] + canvas[3] <= content_bottom + tolerance,
            "canvas {canvas:?} escapes tall content x {content_left}..{content_right} y {content_top}..{content_bottom}"
        );
        for key in ["curve", "drive_db", "bias", "output_db", "mix", "oversample"] {
            let control =
                control_rect(&rt, key).unwrap_or_else(|| panic!("missing tall control {key}"));
            assert!(
                control[0] >= content_left - tolerance
                    && control[0] + control[2] <= content_right + tolerance
                    && control[1] >= content_top - tolerance
                    && control[1] + control[3] <= content_bottom + tolerance,
                "tall {key} {control:?} escapes content x {content_left}..{content_right} y {content_top}..{content_bottom}"
            );
        }
        for key in [&switch_key, &label_key, &axes_key] {
            let item = rect(&rt, key).unwrap_or_else(|| panic!("missing tall transfer {key}"));
            assert!(
                item[0] >= content_left - tolerance
                    && item[0] + item[2] <= content_right + tolerance
                    && item[1] >= content_top - tolerance
                    && item[1] + item[3] <= content_bottom + tolerance,
                "tall transfer {key} {item:?} escapes content x {content_left}..{content_right} y {content_top}..{content_bottom}"
            );
        }
        // Removing the device removes the derived model (no stale alias).
        rt.click("fx-remove");
        rt.frame(0.016);
        assert!(rt.state.transfer_model(&key).is_none());
        assert!(rect(&rt, &format!("{root}-canvas")).is_none());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_shaper_keeps_control_row_and_omits_tall_transfer() -> anyhow::Result<()> {
        use crate::workspace_ui::transfer::TransferHost;
        let mut rt = compact_test_runtime()?;
        rt.click("fx-next-track");
        let track = rt.state.song.doc().tracks()[1].id();
        rt.state.run(move |c| {
            c.insert_builtin(DeviceTarget::Track(track), 0, BuiltinKind::Shaper)?;
            Ok(())
        });
        rt.invalidate();
        rt.frame(0.016);
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let key = shaper_transfer_key(device);
        let root = format!("wui-tf-{key}");
        assert!(
            rt.elements()
                .iter()
                .all(|e| e.key.as_deref().is_none_or(|k| !k.starts_with(root.as_str()))),
            "compact row must not mount the tall transfer graph"
        );
        assert!(rect(&rt, &format!("{root}-canvas")).is_none());
        let pedal = rect(&rt, "fx-pedal-builtin.shaper").expect("compact shaper pedal");
        for control_key in ["curve", "drive_db", "output_db", "mix", "oversample"] {
            let control = control_rect(&rt, control_key)
                .unwrap_or_else(|| panic!("missing compact control {control_key}"));
            assert_inside_compact_content(pedal, control, control_key);
        }
        // The derived model stays available to the host, measured stays empty.
        let model = rt.state.transfer_model(&key).expect("host model");
        assert_eq!(model.key, key);
        assert!(model.measured.is_empty());
        Ok(())
    }

    #[test]
    fn squash_band_selector_swaps_up_down_controls_and_solo_edits() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-squash");
        assert!(rt.find("fx-param-low_down_threshold_db").is_some());
        rt.click("fx-squash-band-1");
        assert!(rt.find("fx-param-low_down_threshold_db").is_none());
        assert!(rt.find("fx-param-mid_down_threshold_db").is_some());
        assert!(rt.find("fx-param-mid_up_threshold_db").is_some());
        rt.click("fx-param-mid_solo");
        assert_eq!(value(&rt, "mid_solo"), 1.0);
        rt.click("fx-param-mid_solo");
        assert_eq!(value(&rt, "mid_solo"), 0.0);
        rt.click("fx-squash-band-2");
        assert!(rt.find("fx-param-high_down_threshold_db").is_some());
        assert!(rt.find("fx-param-high_bypass").is_some());
        rt.click("fx-choice-key-1");
        assert_eq!(value(&rt, "key"), 1.0);
        rt.click("fx-choice-key-0");
        assert_eq!(value(&rt, "key"), 0.0);
        Ok(())
    }

    #[test]
    fn nl2_effects_render_editable_processor_controls() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        for kind in [
            BuiltinKind::FreqShift,
            BuiltinKind::Transient,
            BuiltinKind::Formant,
        ] {
            let track = rt.state.song.doc().tracks()[1].id();
            rt.state.run(move |c| {
                c.insert_builtin(DeviceTarget::Track(track), 0, kind)?;
                Ok(())
            });
            rt.invalidate();
            rt.frame(0.016);
            assert!(
                rect(&rt, &format!("fx-pedal-{}", kind.type_str())).is_some(),
                "{kind:?} should render its pedal shell"
            );
            let first = rizz_dsp::builtin_params(kind)
                .first()
                .unwrap_or_else(|| panic!("{kind:?} descriptor populated"))
                .key;
            assert!(
                rt.find(&format!("fx-param-{first}")).is_some(),
                "{kind:?} renders editable processor controls"
            );
            rt.click("fx-remove");
        }
        Ok(())
    }

    #[test]
    fn nl1_compact_pedals_keep_designed_controls_inside_enclosure() -> anyhow::Result<()> {
        let mut rt = compact_test_runtime()?;
        rt.click("fx-next-track");
        let devices: Vec<(&str, BuiltinKind, Vec<&str>)> = vec![
            (
                "pump",
                BuiltinKind::Pump,
                vec!["curve", "depth", "offset", "smoothing_ms"],
            ),
            (
                "squash",
                BuiltinKind::Squash,
                vec![
                    "depth",
                    "low_hz",
                    "high_hz",
                    "low_down_threshold_db",
                    "low_up_threshold_db",
                    "low_solo",
                ],
            ),
            (
                "auto_filter",
                BuiltinKind::AutoFilter,
                vec![
                    "mode",
                    "cutoff_hz",
                    "resonance",
                    "lfo_shape",
                    "lfo_sync",
                    "lfo_rate_hz",
                    "lfo_depth",
                    "mix",
                ],
            ),
            (
                "shaper",
                BuiltinKind::Shaper,
                vec!["curve", "drive_db", "output_db", "mix", "oversample"],
            ),
            (
                "crush",
                BuiltinKind::Crush,
                vec!["bits", "rate_hz", "jitter", "anti_alias", "mix"],
            ),
        ];
        for (_add, kind, expected) in devices {
            // Set up the pedal directly; the mounted library test covers scrolling.
            let track = rt.state.song.doc().tracks()[1].id();
            rt.state.run(move |c| {
                c.insert_builtin(DeviceTarget::Track(track), 0, kind)?;
                Ok(())
            });
            rt.invalidate();
            rt.frame(0.016);
            assert_eq!(
                rt.state.song.doc().tracks()[1].devices().len(),
                1,
                "insert failed: {}",
                rt.state.notice
            );
            let pedal_key = format!("fx-pedal-{}", kind.type_str());
            let pedal = rect(&rt, &pedal_key).expect("compact pedal enclosure");
            for key in expected {
                let control_key = format!("fx-param-{key}");
                let control =
                    control_rect(&rt, key).unwrap_or_else(|| panic!("missing {control_key}"));
                assert_inside_compact_content(pedal, control, &control_key);
            }
            rt.click("fx-remove");
        }
        Ok(())
    }

    #[test]
    fn eq_graph_drag_previews_then_commits_one_edit_and_cancel_keeps_redo() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-equalizer");
        rt.settle_all();
        let before = rt.state.song.doc().clone();
        let history = rt.state.song.ctl.undo_stack().undo_len();
        let [_, _, w, h] = rect(&rt, "fx-eq-graph").unwrap();
        let (x, y) = rt.find("fx-eq-graph-handle-3").unwrap();
        let target = (x + (w - 62.) / 3., y - (h - 40.) / 6.);
        rt.pointer_down(x, y);
        rt.pointer_move(target.0, target.1);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
        rt.settle_all();
        rt.pointer_down(x, y);
        rt.pointer_up(target.0, target.1);
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        rt.settle_all();
        rt.pointer_down(x, y);
        rt.pointer_move(target.0, target.1);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.fx.band, 2);
        assert!(rt.find("fx-param-band3_gain_db").is_some());
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("fx-eq-readout")
                && e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("+6.0 dB") && t.contains("Preview"))
        }));
        rt.pointer_up(target.0, target.1);
        rt.frame(0.016);
        let params = rt.state.song.doc().tracks()[1].devices()[0].params();
        assert!((params.get("band3_freq_hz").unwrap() - 2500.).abs() < 0.1);
        assert!((params.get("band3_gain_db").unwrap() - 6.).abs() < 0.01);
        assert_eq!(params.get("band3_q"), None);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        rt.settle_all();
        rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - h / 4.);
        rt.frame(0.016);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());
        assert!(rt.state.song.ctl.redo()?);
        Ok(())
    }

    #[test]
    fn eq_and_multiband_band_selectors_swap_focused_controls() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-equalizer");
        assert!(rt.find("fx-param-band1_freq_hz").is_some());
        rt.click("fx-eq-band-2");
        assert!(rt.find("fx-param-band1_freq_hz").is_none());
        assert!(rt.find("fx-param-band3_freq_hz").is_some());

        rt.click("fx-remove");
        rt.click("fx-add-multiband");
        assert!(rt.find("fx-param-low_threshold_db").is_some());
        rt.click("fx-mb-band-2");
        assert!(rt.find("fx-param-low_threshold_db").is_none());
        assert!(rt.find("fx-param-high_threshold_db").is_some());
        Ok(())
    }

    #[test]
    fn pinned_render_plan_range_sums_polarities_and_clamps_normalized_travel() -> anyhow::Result<()>
    {
        let (_fixture, mut rt, device) = modulated_test_runtime()?;
        rt.click("fx-next-track");
        let desc = rizz_dsp::compressor_params()
            .iter()
            .copied()
            .find(|desc| desc.key == "threshold_db")
            .unwrap();
        let close = |a: f32, b: f32| assert!((a - b).abs() < 0.0001, "{a} != {b}");

        // The first fixture modulator contributes ±0.25 normalized travel and
        // the second contributes +0.15 unipolar travel. The default threshold
        // is normalized 0.7, so the summed high end exercises the same 0..1
        // clamp as audio-rate composition.
        let [low, base, high] = rt
            .state
            .song
            .ctl
            .builtin_modulation_range(device, "threshold_db")
            .expect("valid built-in modulation range");
        let expected_base = desc.normalize(desc.default);
        close(base, expected_base);
        close(low, (expected_base - 0.25).clamp(0.0, 1.0));
        close(high, (expected_base + 0.40).clamp(0.0, 1.0));
        assert_eq!(
            high, 1.0,
            "fixture should prove normalized endpoint clamping"
        );
        assert!(
            rt.state
                .song
                .ctl
                .builtin_modulation_range(device, "ratio")
                .is_none(),
            "untargeted parameters have no M2 range"
        );
        assert!(
            rt.state
                .song
                .ctl
                .builtin_modulation_range(device, "detector")
                .is_none(),
            "the fixture's discrete target is invalid and must not produce M2 display data"
        );
        Ok(())
    }

    #[test]
    fn modulation_ring_renders_only_for_valid_targets_and_speaks_range_separately()
    -> anyhow::Result<()> {
        let (_fixture, mut rt, _device) = modulated_test_runtime()?;
        rt.click("fx-next-track");

        assert!(
            rt.find("fx-mod-ring-threshold_db").is_some(),
            "valid bipolar target should render an outer modulation ring"
        );
        assert!(
            rt.find("fx-mod-ring-ratio").is_none(),
            "untargeted parameters must not render a ring"
        );

        let tree = rt.accessibility_json();
        let node = a11y_node_by_key(&tree, "fx-param-threshold_db").expect("threshold a11y node");
        let value = node["value"].as_str().unwrap_or_default();
        assert!(
            !value.contains("Modulation base") && !value.contains("range"),
            "manual value mixed with modulation metadata: {value}"
        );
        let description = node["description"].as_str().unwrap_or_default();
        assert!(
            description.starts_with("Modulation base ")
                && description.contains(", range ")
                && description.contains(" to "),
            "base/range are not a separate accessible description: {description}"
        );

        rt.click("fx-bypass");
        assert!(
            rt.find("fx-mod-ring-threshold_db").is_none(),
            "disabled devices have no live M2 binding and must omit the ring"
        );

        let mut plain = test_runtime()?;
        plain.click("fx-next-track");
        plain.click("fx-add-compressor");
        assert!(
            plain.find("fx-mod-ring-threshold_db").is_none(),
            "an unmodulated compressor must omit the ring"
        );
        Ok(())
    }

    #[test]
    fn key_badge_source_picker_round_trip_and_remove_coupling() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-compressor");
        let owner = rt.state.song.doc().tracks()[1].id();
        let source = rt.state.song.doc().tracks()[0].id();
        let source_name = rt.state.song.doc().tracks()[0].name().to_owned();
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let badge = key_badge_key(device);
        assert!(
            rt.find(&badge).is_some(),
            "compressor should expose its KEY jack"
        );

        let tree = rt.accessibility_json();
        let node = a11y_node_by_key(&tree, &badge).expect("key badge a11y node");
        assert_eq!(node["name"].as_str(), Some("Compressor key input"));
        assert_eq!(node["value"].as_str(), Some("unassigned"));

        rt.click(&badge);
        assert!(rt.find(&format!("fx-key-popup-{device}")).is_some());
        rt.click(&format!("fx-key-source-{device}-{source}"));
        let patch = rizz_engine::mix::v2::Patch::read(rt.state.song.doc().track(owner).unwrap())
            .map_err(anyhow::Error::msg)?;
        assert_eq!(
            patch
                .device_keys
                .iter()
                .find(|key| key.device == device)
                .map(|key| key.source),
            Some(source)
        );
        assert!(rt.find(&format!("fx-key-popup-{device}")).is_none());
        let tree = rt.accessibility_json();
        let node = a11y_node_by_key(&tree, &badge).expect("assigned key badge a11y node");
        let expected_value =
            format!("assigned to {source_name} · Post · Internal detector · Level unavailable");
        assert_eq!(node["value"].as_str(), Some(expected_value.as_str()));

        // Reopen and disconnect through the same semantic mixer intent path.
        rt.click(&badge);
        rt.click(&format!("fx-key-disconnect-{device}"));
        let patch = rizz_engine::mix::v2::Patch::read(rt.state.song.doc().track(owner).unwrap())
            .map_err(anyhow::Error::msg)?;
        assert!(patch.device_keys.iter().all(|key| key.device != device));

        // Rebind, then use the pedal's ordinary remove control. The binding is
        // coupled to removal rather than stranded in the routing patch.
        rt.click(&badge);
        rt.click(&format!("fx-key-source-{device}-{source}"));
        rt.click("fx-remove");
        assert!(
            rt.state
                .song
                .doc()
                .track(owner)
                .unwrap()
                .devices()
                .is_empty()
        );
        let patch = rizz_engine::mix::v2::Patch::read(rt.state.song.doc().track(owner).unwrap())
            .map_err(anyhow::Error::msg)?;
        assert!(patch.device_keys.iter().all(|key| key.device != device));

        // The routing contract exposes exactly the keyable compressor/gate/
        // pump/squash family: upstream `130a8b0a` routed Squash through the
        // shared external detector capability, so it carries a KEY jack too.
        for add in ["pump", "gate", "squash"] {
            rt.click(&format!("fx-add-{add}"));
            let device = rt.state.song.doc().tracks()[1].devices()[0].id();
            assert!(
                rt.find(&key_badge_key(device)).is_some(),
                "{add} should expose its KEY jack"
            );
            rt.click("fx-remove");
        }
        Ok(())
    }

    #[test]
    fn assigned_key_detector_is_a_separate_undoable_choice() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        let source = rt.state.song.doc().tracks()[0].id();
        for add in ["compressor", "gate", "squash", "pump"] {
            rt.click(&format!("fx-add-{add}"));
            let device = rt.state.song.doc().tracks()[1].devices()[0].id();
            let badge = key_badge_key(device);
            let detector = format!("fx-key-detector-{device}");
            rt.click(&badge);
            assert!(rt.find(&detector).is_none());
            rt.click(&format!("fx-key-source-{device}-{source}"));
            let routed = rt.state.song.doc().clone();
            let history = rt.state.song.ctl.undo_stack().undo_len();
            rt.click(&badge);
            if add == "pump" {
                // Routing is the trigger; Pump has no internal/external switch.
                assert!(rt.find(&detector).is_none());
                let tree = rt.accessibility_json();
                let node = a11y_node_by_key(&tree, &badge).unwrap();
                assert!(node["value"].as_str().unwrap().contains("Key trigger"));
                rt.click(&format!("fx-key-disconnect-{device}"));
            } else {
                assert_eq!(value(&rt, "key"), 0.);
                rt.click(&detector);
                assert_eq!(value(&rt, "key"), 1.);
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
                let tree = rt.accessibility_json();
                let node = a11y_node_by_key(&tree, &badge).unwrap();
                let status = node["value"].as_str().unwrap();
                assert!(status.contains("Post · External detector · Level unavailable"));
                assert!(rt.state.song.ctl.undo()?);
                assert!(Arc::ptr_eq(rt.state.song.doc(), &routed));
                assert_eq!(value(&rt, "key"), 0.);
                rt.frame(0.016);
            }
            rt.click("fx-remove");
        }
        Ok(())
    }
    #[cfg(feature = "workspace-experimental")]
    fn multiband_readout(rt: &Runtime<Studio>, key: &str) -> String {
        let readout = format!("wui-mb-{key}-readout");
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(readout.as_str()))
            .and_then(|e| e.text)
            .unwrap_or_default()
    }

    #[cfg(feature = "workspace-experimental")]
    fn multiband_drag(
        rt: &mut Runtime<Studio>,
        device: DeviceId,
        which: Crossover,
        target_hz: f32,
    ) {
        let surface_key = format!("wui-mb-mb-{device}-surface");
        let model_key = format!("mb-{device}");
        let model = <Studio as MultibandHost>::multiband_model(&rt.state, &model_key)
            .expect("multiband model");
        let [left, top, width, height] = rect(rt, &surface_key).expect("multiband surface rect");
        let start_hz = match which {
            Crossover::Low => model.crossover_low,
            Crossover::High => model.crossover_high,
        };
        let x0 = left + crate::workspace_ui::multiband::freq_to_x(&model, start_hz) * width;
        let x1 = left + crate::workspace_ui::multiband::freq_to_x(&model, target_hz) * width;
        let y = top + height / 2.0;
        rt.pointer_move(x0, y);
        rt.pointer_down(x0, y);
        rt.frame(0.016);
        rt.pointer_move(x1, y);
        rt.frame(0.016);
        rt.pointer_up(x1, y);
        rt.frame(0.016);
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn multiband_graph_binds_real_crossovers_with_one_undo_and_truthful_telemetry()
    -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-multiband");
        rt.frame(0.016);
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let model_key = format!("mb-{device}");
        let surface_key = format!("wui-mb-mb-{device}-surface");
        assert!(
            rt.find(&surface_key).is_some(),
            "shared crossover graph mounts on the tall Devices pedal"
        );
        assert!(
            rt.find("fx-param-low_hz").is_some() && rt.find("fx-param-high_hz").is_some(),
            "existing crossover knobs remain mounted"
        );
        let model = <Studio as MultibandHost>::multiband_model(&rt.state, &model_key)
            .expect("real multiband graph model");
        assert_eq!(model.crossover_low, 160.0);
        assert_eq!(model.crossover_high, 3200.0);
        assert_eq!((model.low_min_hz, model.low_max_hz), (40.0, 800.0));
        assert_eq!((model.high_min_hz, model.high_max_hz), (1000.0, 12000.0));
        assert_eq!(model.sample_rate, rt.state.song.ctl.render_rate() as f32);
        assert_eq!(
            model.gain_reduction,
            [None, None, None],
            "no per-band reduction measurements exist; never synthesize them"
        );
        assert!(multiband_readout(&rt, &model_key).contains("160.0 Hz"));
        assert!(multiband_readout(&rt, &model_key).contains("3200.0 Hz"));
        for band in 0..3 {
            let key = format!("wui-mb-{model_key}-gr-{band}");
            let text = rt
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
                .and_then(|e| e.text)
                .unwrap_or_default();
            assert!(
                text.contains("no data"),
                "band {band} must say no data, got {text:?}"
            );
        }

        // The tall graph + ranks must scroll inside the pedal enclosure at
        // common window sizes rather than overlap header/footer chrome.
        let pedal = rect(&rt, "fx-pedal-builtin.multiband").expect("multiband pedal rect");
        let scroll = rect(&rt, "fx-multiband-scroll").expect("multiband scroll viewport");
        assert!(
            scroll[1] >= pedal[1] && scroll[1] + scroll[3] <= pedal[1] + pedal[3],
            "scroll viewport {scroll:?} must stay inside pedal {pedal:?}"
        );
        assert!(scroll[3] >= 200., "usable tall scroll height: {scroll:?}");
        let [left, top, width, height] = rect(&rt, &surface_key).expect("surface rect");
        assert!(
            left >= scroll[0] - 1.0
                && top >= scroll[1] - 1.0
                && top + height <= scroll[1] + scroll[3] + 1.0,
            "graph {left},{top},{width},{height} starts inside scroll viewport {scroll:?}"
        );
        let y = top + height / 2.0;
        let model =
            <Studio as MultibandHost>::multiband_model(&rt.state, &model_key).expect("model");
        let lx =
            left + crate::workspace_ui::multiband::freq_to_x(&model, model.crossover_low) * width;
        let target_x = left + crate::workspace_ui::multiband::freq_to_x(&model, 400.0) * width;
        let before = rt.state.song.doc().clone();
        let history = rt.state.song.ctl.undo_stack().undo_len();
        rt.pointer_move(lx, y);
        rt.pointer_down(lx, y);
        rt.frame(0.016);
        assert!(
            Arc::ptr_eq(&before, rt.state.song.doc()),
            "press alone does not jump or edit"
        );
        assert!(rt.state.song.ctl.undo_stack().in_gesture());
        for step in 1..=3 {
            let x = lx + (target_x - lx) * step as f32 / 3.0;
            rt.pointer_move(x, y);
            rt.frame(0.016);
        }
        assert!(
            !Arc::ptr_eq(&before, rt.state.song.doc()),
            "drag writes the real parameter live"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            history,
            "drag remains one open gesture"
        );
        rt.pointer_up(target_x, y);
        rt.frame(0.016);
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        let low = value(&rt, "low_hz");
        assert!(
            (low - 400.0).abs() < 8.0,
            "low crossover followed pointer: {low}"
        );
        assert_eq!(value(&rt, "high_hz"), 3200.0);
        assert!(multiband_readout(&rt, &model_key).contains(&format!("{low:.1} Hz")));

        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(value(&rt, "low_hz"), 160.0);
        assert!(rt.state.song.ctl.redo()?);
        rt.frame(0.016);
        assert!((value(&rt, "low_hz") - low).abs() < 0.001);
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);

        // Cancel restores the exact original snapshot and records no undo.
        let model =
            <Studio as MultibandHost>::multiband_model(&rt.state, &model_key).expect("model");
        let hx =
            left + crate::workspace_ui::multiband::freq_to_x(&model, model.crossover_high) * width;
        let cancel_x = left + crate::workspace_ui::multiband::freq_to_x(&model, 1200.0) * width;
        let before_cancel = rt.state.song.doc().clone();
        let history = rt.state.song.ctl.undo_stack().undo_len();
        rt.pointer_move(hx, y);
        rt.pointer_down(hx, y);
        rt.frame(0.016);
        rt.pointer_move(cancel_x, y);
        rt.frame(0.016);
        assert!(!Arc::ptr_eq(&before_cancel, rt.state.song.doc()));
        assert!(rt.state.song.ctl.undo_stack().in_gesture());
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(
            Arc::ptr_eq(&before_cancel, rt.state.song.doc()),
            "Cancel restores the original state"
        );
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);

        // Dragging past the processor bounds clamps truthfully and keeps order.
        let model =
            <Studio as MultibandHost>::multiband_model(&rt.state, &model_key).expect("model");
        let lx =
            left + crate::workspace_ui::multiband::freq_to_x(&model, model.crossover_low) * width;
        rt.pointer_move(lx, y);
        rt.pointer_down(lx, y);
        rt.frame(0.016);
        rt.pointer_move(left + width - 1.0, y);
        rt.frame(0.016);
        rt.pointer_up(left + width - 1.0, y);
        rt.frame(0.016);
        assert_eq!(value(&rt, "low_hz"), 800.0, "low clamps to descriptor max");
        let model =
            <Studio as MultibandHost>::multiband_model(&rt.state, &model_key).expect("model");
        let hx =
            left + crate::workspace_ui::multiband::freq_to_x(&model, model.crossover_high) * width;
        rt.pointer_move(hx, y);
        rt.pointer_down(hx, y);
        rt.frame(0.016);
        rt.pointer_move(left, y);
        rt.frame(0.016);
        rt.pointer_up(left, y);
        rt.frame(0.016);
        assert_eq!(
            value(&rt, "high_hz"),
            1000.0,
            "high clamps to descriptor min"
        );
        assert!(
            value(&rt, "low_hz") < value(&rt, "high_hz"),
            "ordering held"
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn multiband_keyboard_and_exact_entry_use_real_bounds_and_stale_guards() -> anyhow::Result<()> {
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-multiband");
        rt.frame(0.016);
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let key = format!("mb-{device}");
        let low_key = format!("wui-mb-{key}-low");
        let high_key = format!("wui-mb-{key}-high");
        let history = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|_, tx| tx.focus(low_key.clone(), true));
        rt.frame(0.016);
        key_press(&mut rt, Key::Right, false);
        assert!(
            (value(&rt, "low_hz") - 320.0).abs() < 0.01,
            "octave up on low"
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        key_press(&mut rt, Key::Right, true);
        let semitone = 320.0 * 2.0_f32.powf(1.0 / 12.0);
        assert!(
            (value(&rt, "low_hz") - semitone).abs() < 0.05,
            "shift semitone step"
        );
        for _ in 0..4 {
            key_press(&mut rt, Key::Right, false);
        }
        assert_eq!(
            value(&rt, "low_hz"),
            800.0,
            "keyboard clamps at the processor max"
        );
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        let low_baseline = value(&rt, "low_hz");
        assert!(low_baseline < 800.0);

        // Exact entry on the high readout.
        rt.update(|_, tx| tx.focus(high_key.clone(), true));
        rt.frame(0.016);
        key_press(&mut rt, Key::Enter, false);
        let entry = format!("wui-mb-{key}-entry-high");
        assert!(
            rt.find(&entry).is_some(),
            "Enter opens exact Hz entry: {}",
            rt.state.notice
        );
        let before_invalid = rt.state.song.doc().clone();
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|s, _| s.fx.multiband.ui.entry_edit_mut().replace_text("500"));
        rt.frame(0.016);
        key_press(&mut rt, Key::Enter, false);
        assert!(rt.find(&entry).is_some(), "invalid entry stays editable");
        assert!(rt.find(&format!("wui-mb-{key}-error-high")).is_some());
        assert!(Arc::ptr_eq(&before_invalid, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_before);

        rt.update(|s, _| s.fx.multiband.ui.entry_edit_mut().replace_text("5000"));
        rt.frame(0.016);
        key_press(&mut rt, Key::Enter, false);
        assert!(
            rt.find(&entry).is_none(),
            "valid entry closes: {}",
            rt.state.notice
        );
        assert_eq!(value(&rt, "high_hz"), 5000.0);
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before + 1,
            "exact entry is one transaction"
        );
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        assert_eq!(value(&rt, "high_hz"), 3200.0);

        // Low keeps its own 800 Hz descriptor max even though 900 < high.
        rt.update(|_, tx| tx.focus(low_key.clone(), true));
        rt.frame(0.016);
        key_press(&mut rt, Key::Enter, false);
        let low_entry = format!("wui-mb-{key}-entry-low");
        assert!(rt.find(&low_entry).is_some());
        rt.update(|s, _| s.fx.multiband.ui.entry_edit_mut().replace_text("900"));
        rt.frame(0.016);
        key_press(&mut rt, Key::Enter, false);
        assert!(rt.find(&format!("wui-mb-{key}-error-low")).is_some());
        assert_eq!(
            value(&rt, "low_hz"),
            low_baseline,
            "entry is validated against processor limits, never clamped silently"
        );
        // Escape cancels exact entry without a write.
        key_press(&mut rt, Key::Escape, false);
        rt.frame(0.016);
        assert!(rt.find(&low_entry).is_none());
        assert!(rt.find(&format!("wui-mb-{key}-error-low")).is_none());
        assert_eq!(value(&rt, "low_hz"), low_baseline);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn multiband_escape_cancels_entry_without_leaving_devices() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::score::Score::load(&path, true)?);
        let track = s.song.doc().tracks()[1].id();
        let mut device = None;
        s.run(|c| {
            device =
                Some(c.insert_builtin(DeviceTarget::Track(track), 0, BuiltinKind::Multiband)?);
            Ok(())
        });
        let device = device.expect("inserted multiband");
        s.select_track(1);
        s.switch(crate::Page::Devices);
        s.fx.device = Some(device);
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        let key = format!("mb-{device}");
        let low = format!("wui-mb-{key}-low");
        rt.update(|_, tx| tx.focus(low.clone(), true));
        rt.frame(0.016);
        key_press(&mut rt, Key::Enter, false);
        let entry_key = format!("wui-mb-{key}-entry-low");
        assert!(
            rt.find(&entry_key).is_some(),
            "exact entry opened: {}",
            rt.state.notice
        );
        let before = rt.state.song.doc().clone();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|s, _| s.fx.multiband.ui.entry_edit_mut().replace_text("abc"));
        rt.frame(0.016);
        key_press(&mut rt, Key::Enter, false);
        assert!(rt.find(&entry_key).is_some(), "invalid entry stays open");
        let error_key = format!("wui-mb-{key}-error-low");
        assert!(rt.find(&error_key).is_some(), "error visible before Escape");
        key_press(&mut rt, Key::Escape, false);
        rt.frame(0.016);
        assert!(rt.find(&entry_key).is_none(), "Escape closes exact entry");
        assert!(
            rt.state.page == crate::Page::Devices,
            "Escape must stay on Devices: {}",
            rt.state.notice
        );
        assert_eq!(rt.presented_focus_key().as_deref(), Some(low.as_str()));
        assert!(
            rt.find(&error_key).is_none(),
            "error clears with cancellation"
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn multiband_crossovers_save_and_cold_reopen() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("fx-mb-save-{}", rizz_core::ProjectId::new()));
        fs::create_dir(&dir)?;
        let _guard = Fixture(dir.clone());
        let path = copy_afterglow(&dir)?;
        let mut rt = Runtime::new(
            Studio::new(crate::score::Score::load(&path, true)?),
            large_test_view,
            (1100., 760.),
            Env::new(true, 1.),
        );
        rt.click("fx-next-track");
        rt.click("fx-add-multiband");
        rt.frame(0.016);
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let model_key = format!("mb-{device}");
        multiband_drag(&mut rt, device, Crossover::Low, 500.0);
        multiband_drag(&mut rt, device, Crossover::High, 6000.0);
        let low = value(&rt, "low_hz");
        let high = value(&rt, "high_hz");
        assert!((low - 500.0).abs() < 10.0, "low drag landed: {low}");
        assert!((high - 6000.0).abs() < 80.0, "high drag landed: {high}");
        let saved = rt.state.song.ctl.save_copy_to(dir.join("Multiband.rizz"))?;
        drop(rt);
        let mut reopened = Runtime::new(
            Studio::new(crate::score::Score::load(&saved, true)?),
            large_test_view,
            (1100., 760.),
            Env::new(true, 1.),
        );
        reopened.click("fx-next-track");
        reopened.frame(0.016);
        let slot = &reopened.state.song.doc().tracks()[1].devices()[0];
        assert_eq!(slot.id(), device);
        assert!(
            (slot.params().get("low_hz").unwrap() - low).abs() < 0.01,
            "saved low crossover"
        );
        assert!(
            (slot.params().get("high_hz").unwrap() - high).abs() < 0.01,
            "saved high crossover"
        );
        let model = <Studio as MultibandHost>::multiband_model(&reopened.state, &model_key)
            .expect("reopened graph model");
        assert_eq!(model.crossover_low, low);
        assert_eq!(model.crossover_high, high);
        assert!(
            reopened
                .find(&format!("wui-mb-mb-{device}-surface"))
                .is_some()
        );
        let readout = multiband_readout(&reopened, &model_key);
        assert!(
            readout.contains(&format!("{low:.1} Hz")) && readout.contains(&format!("{high:.1} Hz"))
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn multiband_graph_drag_preserves_automation_lane_ownership() -> anyhow::Result<()> {
        use rizz_engine::automation::{Point, Shape};
        let mut rt = test_runtime()?;
        rt.click("fx-next-track");
        rt.click("fx-add-multiband");
        rt.frame(0.016);
        let track = rt.state.song.doc().tracks()[1].id();
        let device = rt.state.song.doc().tracks()[1].devices()[0].id();
        let target = rizz_core::edit::DeviceTarget::Track(track);
        let point = Point {
            tick: 0,
            value: 300.0,
            shape: Shape::Linear,
        };
        rt.state
            .song
            .ctl
            .edit_automation(target, device, "low_hz", None, Some(point))?;
        rt.frame(0.016);
        let lane = rt
            .state
            .song
            .ctl
            .automation_lane(target, device, "low_hz")?;
        assert_eq!(lane.points, vec![point]);
        let history = rt.state.song.ctl.undo_stack().undo_len();
        multiband_drag(&mut rt, device, Crossover::Low, 600.0);
        assert!((value(&rt, "low_hz") - 600.0).abs() < 15.0);
        assert_eq!(
            rt.state
                .song
                .ctl
                .automation_lane(target, device, "low_hz")?,
            lane,
            "crossover drag edits the base value, never the automation lane"
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .song
                .ctl
                .automation_lane(target, device, "low_hz")?,
            lane
        );
        assert_eq!(value(&rt, "low_hz"), 160.0);
        Ok(())
    }

    /// MEASUREMENT-ONLY baseline: focus-stop counts per Forge editor page
    /// (Sound/Matrix/Perform) in the docked editor, recorded before the Linux
    /// docked-composite rework lands. Run with
    /// `cargo test --bin studio measure_forge -- --ignored --nocapture`.
    /// Note: `forge-apply` is absent while the draft is clean — a dirty draft
    /// adds exactly one stop on every page.
    #[test]
    #[ignore = "baseline measurement utility"]
    fn measure_forge_editor_page_focus_baselines() -> anyhow::Result<()> {
        let folder = std::env::temp_dir().join(format!(
            "rune-forge-baseline-{}",
            rizz_core::ProjectId::new()
        ));
        fs::create_dir(&folder)?;
        let path = folder.join("Song.rizz");
        crate::Controller::create(&path)?;
        let mut s = Studio::new(crate::score::Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let midi = folder.join("note.mid");
        fs::write(&midi, b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0")?;
        s.song.ctl.import_midi(track, &midi)?;
        crate::browser_forge::apply(&mut s, rizz_dsp::forge::presets::ALL[0].name, 0);
        let mut installed = false;
        for _ in 0..5_000 {
            match s.song.ctl.poll_forge_edit() {
                rizzdaw_rune::controller::forge::ForgeEditPoll::Running => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                rizzdaw_rune::controller::forge::ForgeEditPoll::Finished(result) => {
                    result.map_err(anyhow::Error::msg)?;
                    installed = true;
                    break;
                }
                rizzdaw_rune::controller::forge::ForgeEditPoll::None => break,
            }
        }
        assert!(installed, "forge print never finished");
        assert!(
            s.song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument()
                .is_some(),
            "forge instrument never installed"
        );
        s.song.reindex();
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| view(s, 900., 360.),
            (900., 360.),
            Env::new(true, 1.),
        );
        rt.click("forge-edit");
        rt.frame(0.016);

        for (tab, label) in [
            (None, "Sound"),
            (Some("forge-tab-Matrix"), "Matrix"),
            (Some("forge-tab-Perform"), "Perform"),
        ] {
            if let Some(key) = tab {
                rt.click(key);
                rt.frame(0.016);
            }
            let focusable: Vec<String> = rt
                .elements()
                .into_iter()
                .filter(|e| e.focusable)
                .filter_map(|e| e.key)
                .collect();
            let forge: Vec<&String> = focusable
                .iter()
                .filter(|k| k.starts_with("forge-"))
                .collect();
            println!(
                "BASELINE page={label} forge-focusable={} total-focusable={} keys={forge:?}",
                forge.len(),
                focusable.len()
            );
        }
        let _ = fs::remove_dir_all(&folder);
        Ok(())
    }
}
