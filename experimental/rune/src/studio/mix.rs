//! Studio's mixing console. The document controller owns persistent edits;
//! this module owns gesture state, exact-entry drafts and meter ballistics.
use super::{Studio, Style};
use rizz_core::edit::{EditCommand, TrackMix};
use rizz_core::engine_api::{MeterFrame, MeterTarget};
use rizz_core::{Db, Track, TrackId};
use rizz_engine::mix::v2;
use rizzdaw_rune::{
    controller::{MasterCeiling, Telemetry},
    controls::{Control, EntryError, Input, Meter, Parameter},
    design::{CAPTION, Direction, HAIRLINE, LABEL, NUMBER, SECTION, Tokens},
    mixer::{Action, ReturnKind, SendSlot, Strip as RoutingStrip},
};
use rune::{
    Align, Color, El, Key, LineCap, ScrollSpec, Shape, Side, TextEdit, TextStyle, Tx, canvas, el,
    row, text,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};

#[path = "mix/bank.rs"]
mod bank;
#[cfg(feature = "workspace-experimental")]
#[path = "mix/chooser.rs"]
mod chooser;
#[path = "mix/console.rs"]
mod console;
#[cfg(feature = "workspace-experimental")]
#[path = "mix/detail.rs"]
mod detail;
#[path = "mix/group.rs"]
mod group;

/// Protect uncommitted mixer previews from commands in another panel.
pub(super) fn busy(s: &Studio) -> bool {
    group::busy(s)
}
#[cfg(feature = "workspace-experimental")]
#[path = "mix/history.rs"]
mod history;
#[cfg(feature = "workspace-experimental")]
#[path = "mix/inserts.rs"]
mod inserts;
#[cfg(test)]
#[path = "mix/mounted_tests.rs"]
mod mounted_tests;
#[cfg(feature = "workspace-experimental")]
#[path = "mix/navigator.rs"]
mod navigator;
#[cfg(feature = "workspace-experimental")]
#[path = "mix/point.rs"]
mod point;
#[path = "mix/precision.rs"]
mod precision;
#[cfg(feature = "workspace-experimental")]
#[path = "mix/routes.rs"]
mod routes;
#[cfg(feature = "workspace-experimental")]
#[path = "mix/send_entry.rs"]
mod send_entry;
#[path = "mix/sends.rs"]
mod sends;

const WORKSPACE: bool = cfg!(feature = "workspace-experimental");

const MICRO: TextStyle = TextStyle::new(9.0, 600.0).mono().lh(11.0);
const SMALL_NUMBER: TextStyle = TextStyle::new(11.0, 600.0).mono().lh(14.0);
const STRIP_LABEL: TextStyle = TextStyle::new(14.0, 600.0).lh(16.0);
const STRIP_VALUE: TextStyle = TextStyle::new(14.0, 600.0).mono().lh(16.0);
const STRIP_META: TextStyle = TextStyle::new(11.0, 550.0).lh(14.0);
const HEADER_H: f32 = 52.0;
const BANK_GUTTER: f32 = 12.;
const MIN_BANK_SLOTS: usize = 6;
const MAX_FLEX_SLOTS: usize = 8;
const NAME_X: f32 = 12.;
const BADGE_RIGHT: f32 = 32.;
const PAN_Y: f32 = 55.0;
const PAN_H: f32 = 44.0;
const PAN_DRAG: &str = "Drag left or right. Hold Shift for 10× finer movement. Click to focus for wheel steps. Double-click or Ctrl-click for centre. Page Up/Down to step; Enter to type.";
const PAN_TYPE: &str = "Click or press Enter to type pan: -0.25 = 25L, +0.25 = 25R, 0 to reset. Page Up/Down to adjust; Shift for fine steps.";
const PAN_OFFLINE: &str = "Pan unavailable · reconnect audio in Settings";
const BUTTON_Y: f32 = 103.0;
const BUTTON_H: f32 = 24.0;
const BOTTOM_H: f32 = 68.0;
const ROUTE_Y: f32 = 134.0;
const ROUTE_ROW_H: f32 = 18.0;
const ROUTE_GAP: f32 = 1.0;
const ROUTE_PAD: f32 = 4.0;
const ROUTED_HEAD: f32 = 10.;
const FADER_FOOT: f32 = 6.;
// Routing can scroll, but leave the cap and L/R labels outside the usable throw.
const MIN_FADER_SPACE: f32 = if WORKSPACE {
    100. + ROUTED_HEAD + FADER_FOOT
} else {
    88.
};
const _: () = assert!(BUTTON_H >= 24.0);

/// Height-adaptive strip sections. Routing yields first, then the sections
/// compress in tiers to stay within the bottom panel.
///
/// * full (h >= 240): every section at its designed position.
/// * compact (181..240): the pan row hides (it stays reachable through the
///   roving composite) and the switch row moves up into its place.
/// * cramped (123..181): the peak row also hides and the volume readout drops
///   to the bottom edge.
/// * minimal (h < 123): the readout hides as well; the fader keeps whatever
///   travel remains. Elements may visually overlap below this floor, but every
///   position stays derived from the strip bounds so nothing escapes the strip.
#[derive(Clone, Copy, Debug)]
struct Sections {
    pan_visible: bool,
    peak_visible: bool,
    readout_visible: bool,
    button_y: f32,
    fader_top: f32,
    bottom_h: f32,
    readout_y: f32,
    peak_y: f32,
}

impl Sections {
    fn for_height(height: f32) -> Self {
        // Tier boundaries: compact is structurally sound down to 89 + 68 = 157,
        // but below 181 its travel turns vestigial, so the peak row yields its
        // 26 pt to the fader there. Cramped stays non-overlapping down to
        // 89 + 34 = 123; below that the readout hides as well and the fader
        // keeps whatever remains. Every position derives from the strip bounds,
        // so nothing escapes the strip at any height.
        let compact = height < 240.0;
        let cramped = height < 181.0;
        let minimal = height < 123.0;
        let button_y = if compact { PAN_Y } else { BUTTON_Y };
        let fader_top = button_y + BUTTON_H + 10.0;
        let bottom_h = if minimal {
            12.0
        } else if cramped {
            42.0
        } else {
            BOTTOM_H
        };
        let readout_y = if cramped {
            height - 34.0
        } else {
            height - 60.0
        };
        Self {
            pan_visible: !compact,
            peak_visible: !cramped,
            readout_visible: !minimal,
            button_y,
            fader_top,
            bottom_h,
            readout_y,
            peak_y: height - 31.0,
        }
    }
}

#[derive(Default)]
pub struct State {
    group: group::State,
    bank: RefCell<Option<Arc<bank::Projection>>>,
    controls: RefCell<HashMap<Target, Control>>,
    routing_controls: RefCell<HashMap<RoutingTarget, Control>>,
    meters: RefCell<Meters>,
    #[cfg(feature = "workspace-experimental")]
    detail: detail::State,
    #[cfg(feature = "workspace-experimental")]
    history: history::History,
    #[cfg(feature = "workspace-experimental")]
    navigator: navigator::State,
    #[cfg(feature = "workspace-experimental")]
    point: point::State,
    entry: Option<Entry>,
    routing_entry: Option<RoutingEntry>,
    expanded_sends: HashSet<TrackId>,
    folded_groups: HashSet<TrackId>,
    sends: sends::State,
    #[cfg(feature = "workspace-experimental")]
    chooser: chooser::State,
    #[cfg(feature = "workspace-experimental")]
    send_entry: send_entry::State,
    duck_trigger_drafts: HashMap<TrackId, bool>,
    popup: Option<RoutingPopup>,
    #[cfg(feature = "workspace-experimental")]
    route_generation: u64,
    cursor: Option<MixerStrip>,
    control_row: MixerControlRow,
    control_column: usize,
    page_owner: Option<MixerControlItem>,
    wheel_owner: Option<(MixerControlItem, f64)>,
}

struct Entry {
    target: Target,
    binding: precision::Binding,
    edit: TextEdit,
    error: Option<EntryError>,
    blur_pending: bool,
    menu_suspended: bool,
}

struct RoutingEntry {
    target: RoutingTarget,
    send: Option<sends::Binding>,
    edit: TextEdit,
    error: Option<EntryError>,
    blur_pending: bool,
    menu_suspended: bool,
}

/// Menus borrow keyboard focus transiently. They do not count as the user
/// choosing another editor, even though Rune necessarily blurs the text field
/// while the menu is active.
fn menu_focus_transient(s: &Studio) -> bool {
    s.menus.is_open() || s.menus.access_keys_active()
}

fn menu_focus_restore_safe(s: &Studio) -> bool {
    !menu_focus_transient(s)
        && s.prompt.is_none()
        && !s.commands.is_open()
        && !s.dock.modal()
        && s.forge.replace.is_none()
        && !s.project_path.active()
        && !s.collect.reviewing()
        && !s.link.open
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoutingPopup {
    #[cfg(feature = "workspace-experimental")]
    Insert(precision::Binding),
    #[cfg(feature = "workspace-experimental")]
    Routes(routes::Owner),
    Send {
        track: TrackId,
        index: usize,
    },
    Duck {
        track: TrackId,
    },
    AddReturn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MixerStrip {
    Track(TrackId),
    Master,
}

impl MixerStrip {
    fn key_part(self) -> String {
        match self {
            Self::Track(id) => id.to_string(),
            Self::Master => "master".into(),
        }
    }
}

/// Vertical control rows inside one mixer strip. Pan, switches and sends
/// have horizontal sub-items; `control_column` addresses those without making
/// them independent focus stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MixerControlRow {
    AddReturn,
    #[default]
    Select,
    Pan,
    Switches,
    Send(usize),
    SendControl,
    Duck,
    Volume,
    VolumeReadout,
    Peak,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MixerControlItem {
    AddReturn,
    Select(TrackId),
    GroupFold(TrackId),
    Pan { target: Target, readout: bool },
    Mute(TrackId),
    Solo(TrackId),
    SendTarget { track: TrackId, index: usize },
    SendLevel { target: RoutingTarget },
    SendAdd { track: TrackId, index: usize },
    SendExpander { track: TrackId },
    Duck { track: TrackId },
    Volume { target: Target, readout: bool },
    Peak { bus: Option<TrackId> },
}

impl MixerControlItem {
    fn key(self) -> String {
        match self {
            Self::AddReturn => "mix-add-return".into(),
            Self::Select(track) => format!("mix-select-{track}"),
            Self::GroupFold(track) => format!("mix-group-fold-{track}"),
            Self::Pan { target, readout } | Self::Volume { target, readout } => {
                if readout {
                    format!("mix-readout-{}", target.key())
                } else {
                    format!("mix-{}", target.key())
                }
            }
            Self::Mute(track) => format!("mix-mute-{track}"),
            Self::Solo(track) => format!("mix-solo-{track}"),
            Self::SendTarget { track, index } | Self::SendAdd { track, index } => {
                send_target_key(track, index)
            }
            Self::SendLevel { target } => target.control_key(),
            Self::SendExpander { track } => format!("mix-send-expander-{track}"),
            Self::Duck { track } => duck_row_key(track),
            Self::Peak { bus } => format!(
                "mix-peak-{}",
                bus.map_or_else(|| "master".into(), |id| id.to_string())
            ),
        }
    }

    fn value_target(self) -> Option<Target> {
        match self {
            Self::Pan { target, .. } | Self::Volume { target, .. } => Some(target),
            _ => None,
        }
    }

    fn key_hints(self) -> (&'static str, &'static str) {
        match self {
            Self::Select(_) => (
                "select",
                "Enter: select track · ↓ Pan · R Sends · I Inserts",
            ),
            Self::GroupFold(_) => ("fold", "Enter folds or expands the group"),
            Self::Pan { .. } => ("pan", "Enter: type pan · PgUp/PgDn adjust · Shift fine"),
            Self::Mute(_) => ("mute", "Enter toggles mute · → Solo"),
            Self::Solo(_) => ("solo", "Enter toggles solo · ← Mute"),
            Self::SendTarget { .. } => ("send", "Enter edits the send · → selects gain"),
            Self::SendLevel { .. } => ("gain", "← Target · Enter: type gain · PgUp/PgDn adjust"),
            Self::SendAdd { .. } => ("add", "Enter adds a send"),
            Self::SendExpander { .. } => ("sends", "Enter expands or collapses sends"),
            Self::Duck { .. } => ("duck", "Enter opens ducking settings"),
            Self::Volume { .. } => ("level", "Enter: type dB · PgUp/PgDn adjust · Shift fine"),
            Self::Peak { .. } => ("reset", "Enter resets peak hold · Bright bar: RMS"),
            Self::AddReturn => ("add", "Enter adds a return or group"),
        }
    }

    fn adjust(self, s: &mut Studio, input: Input, tx: &mut Tx) -> bool {
        if let Some(target) = self.value_target() {
            dispatch_input(s, target, input, tx);
        } else if let Self::SendLevel { target } = self {
            // A stale send binding discarded by poll must not be recaptured on repeat.
            if s.mix.page_owner.is_none() || s.mix.sends.gestures.contains_key(&target) {
                dispatch_routing_input(s, target, input, tx);
            }
        } else {
            return false;
        }
        true
    }
}

fn send_control_item_at(
    strip: &RoutingStrip,
    expanded: bool,
    column: usize,
) -> Option<MixerControlItem> {
    let track = strip.track;
    let len = strip.sends.len();
    let can_add = len < 8;
    let add_index = len;
    if !expanded && len > 2 {
        return (column == 0).then_some(MixerControlItem::SendExpander { track });
    }
    if expanded && len > 2 {
        if can_add {
            return match column {
                0 => Some(MixerControlItem::SendAdd {
                    track,
                    index: add_index,
                }),
                1 => Some(MixerControlItem::SendExpander { track }),
                _ => None,
            };
        }
        return (column == 0).then_some(MixerControlItem::SendExpander { track });
    }
    if can_add {
        return (column == 0).then_some(MixerControlItem::SendAdd {
            track,
            index: add_index,
        });
    }
    None
}

fn control_rows(
    master: bool,
    routing: Option<&RoutingStrip>,
    expanded: bool,
    layout: Option<RoutingLayout>,
) -> Vec<MixerControlRow> {
    if master {
        return vec![
            MixerControlRow::AddReturn,
            MixerControlRow::Volume,
            MixerControlRow::VolumeReadout,
            MixerControlRow::Peak,
        ];
    }
    let mut rows = vec![
        MixerControlRow::Select,
        MixerControlRow::Pan,
        MixerControlRow::Switches,
    ];
    if let (Some(strip), Some(layout)) = (routing, layout)
        && layout.viewport_height > 0.0
    {
        rows.extend((0..layout.visible).map(MixerControlRow::Send));
        if send_control_item_at(strip, expanded, 0).is_some() {
            rows.push(MixerControlRow::SendControl);
        }
        rows.push(MixerControlRow::Duck);
    }
    rows.extend([
        MixerControlRow::Volume,
        MixerControlRow::VolumeReadout,
        MixerControlRow::Peak,
    ]);
    rows
}

struct StripRoving<'a> {
    active_strip: MixerStrip,
    strip: MixerStrip,
    rows: &'a [MixerControlRow],
    strip_position: usize,
    group: bool,
    route: Option<&'a RoutingStrip>,
    expanded: bool,
    layout: Option<RoutingLayout>,
}

impl StripRoving<'_> {
    fn item_at(&self, row: MixerControlRow, column: usize) -> Option<MixerControlItem> {
        match (self.strip, row) {
            (MixerStrip::Master, MixerControlRow::AddReturn) if column == 0 => {
                Some(MixerControlItem::AddReturn)
            }
            (MixerStrip::Master, MixerControlRow::Volume) if column == 0 => {
                Some(MixerControlItem::Volume {
                    target: Target::Volume(None),
                    readout: false,
                })
            }
            (MixerStrip::Master, MixerControlRow::VolumeReadout) if column == 0 => {
                Some(MixerControlItem::Volume {
                    target: Target::Volume(None),
                    readout: true,
                })
            }
            (MixerStrip::Master, MixerControlRow::Peak) if column == 0 => {
                Some(MixerControlItem::Peak { bus: None })
            }
            (MixerStrip::Track(track), MixerControlRow::Select) => match column {
                0 => Some(MixerControlItem::Select(track)),
                1 if self.group => Some(MixerControlItem::GroupFold(track)),
                _ => None,
            },
            (MixerStrip::Track(track), MixerControlRow::Pan) => match column {
                0 => Some(MixerControlItem::Pan {
                    target: Target::Pan(track),
                    readout: false,
                }),
                1 => Some(MixerControlItem::Pan {
                    target: Target::Pan(track),
                    readout: true,
                }),
                _ => None,
            },
            (MixerStrip::Track(track), MixerControlRow::Switches) => match column {
                0 => Some(MixerControlItem::Mute(track)),
                1 => Some(MixerControlItem::Solo(track)),
                _ => None,
            },
            (MixerStrip::Track(_), MixerControlRow::Send(index)) => {
                let layout = self.layout.filter(|layout| layout.viewport_height > 0.0)?;
                let strip = self.route?;
                if index >= layout.visible || strip.sends.get(index).is_none() {
                    return None;
                }
                match column {
                    0 => Some(MixerControlItem::SendTarget {
                        track: strip.track,
                        index,
                    }),
                    1 => Some(MixerControlItem::SendLevel {
                        target: RoutingTarget::SendLevel {
                            track: strip.track,
                            index,
                        },
                    }),
                    _ => None,
                }
            }
            (MixerStrip::Track(_), MixerControlRow::SendControl) => {
                if self
                    .layout
                    .is_none_or(|layout| layout.viewport_height <= 0.0)
                {
                    return None;
                }
                send_control_item_at(self.route?, self.expanded, column)
            }
            (MixerStrip::Track(_), MixerControlRow::Duck) if column == 0 => {
                if self
                    .layout
                    .is_none_or(|layout| layout.viewport_height <= 0.0)
                {
                    return None;
                }
                Some(MixerControlItem::Duck {
                    track: self.route?.track,
                })
            }
            (MixerStrip::Track(track), MixerControlRow::Volume) if column == 0 => {
                Some(MixerControlItem::Volume {
                    target: Target::Volume(Some(track)),
                    readout: false,
                })
            }
            (MixerStrip::Track(track), MixerControlRow::VolumeReadout) if column == 0 => {
                Some(MixerControlItem::Volume {
                    target: Target::Volume(Some(track)),
                    readout: true,
                })
            }
            (MixerStrip::Track(track), MixerControlRow::Peak) if column == 0 => {
                Some(MixerControlItem::Peak { bus: Some(track) })
            }
            _ => None,
        }
    }

    fn item_count(&self, row: MixerControlRow) -> usize {
        (0..4)
            .find(|&column| self.item_at(row, column).is_none())
            .unwrap_or(4)
    }

    fn item_column(&self, row: MixerControlRow, item: MixerControlItem) -> usize {
        (0..4)
            .find(|&column| self.item_at(row, column) == Some(item))
            .unwrap_or(0)
    }

    fn active_position(&self, s: &Studio) -> (MixerControlRow, usize) {
        let row = if self.rows.contains(&s.mix.control_row) {
            s.mix.control_row
        } else if self.rows.contains(&MixerControlRow::Volume) {
            MixerControlRow::Volume
        } else {
            self.rows[0]
        };
        let count = self.item_count(row).max(1);
        (row, s.mix.control_column.min(count - 1))
    }

    fn is_active(&self, s: &Studio, row: MixerControlRow, item: MixerControlItem) -> bool {
        if self.active_strip != self.strip {
            return false;
        }
        let (active_row, column) = self.active_position(s);
        active_row == row && self.item_at(row, column) == Some(item)
    }
}

/// Rune can paint a child’s ordinary ring when its focusable ancestor owns
/// keyboard focus. Clear the ring supplied by the shared button styles, including
/// on pointer-only shortcuts. Only the active descendant opts back in below.
fn bank_child(element: El) -> El {
    element
        .focusable(false)
        .focus_ring(0., 0., Color::TRANSPARENT)
}

/// Mark one strip control as composite content: pointer behavior stays local,
/// while keyboard focus and arrows belong to `mix-bank`. Pressing the item
/// also publishes its position to the virtual cursor.
fn roving_item(
    s: &Studio,
    element: El,
    row: MixerControlRow,
    item: MixerControlItem,
    context: &StripRoving,
    t: Tokens,
) -> El {
    let active = context.is_active(s, row, item);
    let row_index = context.rows.iter().position(|r| *r == row).unwrap_or(0) + 1;
    let column = context.item_column(row, item);
    let last_column = context.item_count(row).saturating_sub(1);
    let strip = context.strip;
    let mut element = bank_child(element)
        .focus_selected(active)
        .row_index(row_index)
        .column_index(context.strip_position * 2 + column + 1)
        .chain_on_press(move |s: &mut Studio| {
            s.mix.cursor = Some(strip);
            s.mix.control_row = row;
            s.mix.control_column = column;
        });
    if active {
        element = element.focus_ring_for("mix-bank", 2.0, 1.0, t.accent);
    }
    if matches!(
        item,
        MixerControlItem::Pan { readout: false, .. }
            | MixerControlItem::Volume { readout: false, .. }
            | MixerControlItem::SendLevel { .. }
    ) {
        let revision = s.song.ctl.document_revision();
        element = element.on_wheel(move |s: &mut Studio, w, tx| {
            // Focus belongs to the grid, so check the live cell too. Scrolling
            // a bank can carry many different sliders under a stationary mouse.
            if tx.focused() != Some("mix-bank") || w.touch {
                return false;
            }
            if w.cancelled {
                return finish_wheel(s, Input::WheelCancel, tx);
            }
            let now = tx.clock();
            if s.mix.wheel_owner.is_some_and(|(_, due)| now >= due) {
                finish_wheel(s, Input::WheelEnd, tx);
            }
            let ended = w.phase == rune::GesturePhase::Ended;
            if w.momentum {
                // Swallow the tail of our own adjustment so it cannot fling
                // the bank. Momentum from ordinary scrolling still bubbles.
                return if ended {
                    finish_wheel(s, Input::WheelEnd, tx)
                } else {
                    s.mix.wheel_owner.is_some()
                };
            }
            let dy = w.unrouted_dy.unwrap_or(w.dy);
            if w.mods.cmd
                || w.mods.ctrl
                || w.mods.logo
                || w.mods.alt
                || (!w.mods.shift && w.dx.abs() > dy.abs())
                || s.mix.cursor != Some(strip)
                || s.mix.control_row != row
                || s.mix.control_column.min(last_column) != column
                || s.mix.page_owner.is_some()
                || s.mix.wheel_owner.is_some_and(|(owner, _)| owner != item)
                || (matches!(item, MixerControlItem::SendLevel { .. })
                    && s.song.ctl.document_revision() != revision)
            {
                return ended && finish_wheel(s, Input::WheelEnd, tx);
            }
            let ticks = w.ticks.unwrap_or(dy / 40.);
            if ticks.is_finite() && ticks != 0. {
                if s.mix.wheel_owner.is_none() && busy(s) {
                    return false;
                }
                let input = Input::Wheel {
                    ticks,
                    fine: w.mods.shift,
                    now,
                };
                item.adjust(s, input, tx);
                let due = now + rizzdaw_rune::controls::WHEEL_IDLE;
                s.mix.wheel_owner = Some((item, due));
                tx.wake_at(due);
            }
            if ended {
                return finish_wheel(s, Input::WheelEnd, tx);
            }
            s.mix.wheel_owner.is_some()
        });
    }
    element
}

fn finish_wheel(s: &mut Studio, input: Input, tx: &mut Tx) -> bool {
    s.mix
        .wheel_owner
        .take()
        .is_some_and(|(owner, _)| owner.adjust(s, input, tx))
}

/// Latch peaks during Devices/Notes performance too. Switching to the mixer
/// cancels the keybed, so waiting for a strip redraw can miss the whole note.
pub(super) fn measure(s: &mut Studio, frame: Option<&Telemetry>) {
    s.mix.meters.get_mut().update(frame);
    #[cfg(feature = "workspace-experimental")]
    history::measure(s, frame);
}

#[derive(Default)]
struct Meters {
    last: Option<(u64, Instant)>,
    buses: HashMap<Option<TrackId>, Meter>,
}

impl Meters {
    fn valid_pair(id: Option<TrackId>, m: &MeterFrame) -> bool {
        m.target == id.map_or(MeterTarget::Master, MeterTarget::Track)
            && [m.peak_l, m.peak_r]
                .iter()
                .all(|&v| v.is_finite() && v >= 0.)
    }

    // A partial drain can omit a whole bus. Keep its latch for the next
    // measurement, but never present the cached bars as a current reading.
    fn reading(&self, frame: Option<&Telemetry>, id: Option<TrackId>) -> Meter {
        let Some(current) = frame
            .filter(|f| {
                self.last
                    .is_some_and(|(serial, _)| serial == f.meter_serial)
            })
            .and_then(|f| match id {
                Some(id) => f.tracks.get(&id),
                None => f.master.as_ref(),
            })
            .filter(|m| Self::valid_pair(id, m))
        else {
            return Meter::default();
        };
        let mut meter = self.buses.get(&id).copied().unwrap_or_default();
        for (db, rms) in meter.rms_db.iter_mut().zip([current.rms_l, current.rms_r]) {
            if !rms.is_finite() || rms < 0. {
                // Only on the display copy: measured silence is finite (-60).
                *db = f32::NEG_INFINITY;
            }
        }
        meter
    }

    fn update(&mut self, frame: Option<&Telemetry>) {
        let Some(f) = frame.filter(|f| !f.device_lost && !f.status.fault_reset) else {
            // Measurement is gone, not silent: drop every stale trace and let
            // the strips identify the signal as unavailable.
            for meter in self.buses.values_mut() {
                meter.mark_unavailable();
            }
            self.last = None;
            return;
        };
        if self
            .last
            .is_some_and(|(serial, _)| serial == f.meter_serial)
        {
            return; // e.g. a latch clear redrew before the next measurement
        }
        // Measurements flow whenever the engine runs, independent of the
        // transport: live monitor input is measured on its track and the
        // master while stopped, and silence is itself a measured zero that
        // advances the bar decay. The serial is the only honest freshness
        // key — the transport position freezes when the transport does.
        let now = Instant::now();
        let dt = self
            .last
            .replace((f.meter_serial, now))
            .map_or(0., |(_, at)| (now - at).as_secs_f32());
        for (id, m) in f
            .tracks
            .iter()
            .map(|(&id, m)| (Some(id), m))
            .chain(f.master.iter().map(|m| (None, m)))
        {
            // A misaddressed drain must never become a later strip’s held peak.
            if !Self::valid_pair(id, m) {
                continue;
            }
            let rms = [m.rms_l, m.rms_r].map(|v| v.max(0.));
            self.buses
                .entry(id)
                .or_default()
                .update([m.peak_l, m.peak_r], rms, dt);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Target {
    Pan(TrackId),
    Volume(Option<TrackId>),
}

impl Target {
    fn parameter(self) -> Parameter {
        match self {
            Self::Pan(_) => Parameter::Pan,
            Self::Volume(_) => Parameter::Volume,
        }
    }

    fn key(self) -> String {
        match self {
            Self::Pan(id) => format!("pan-{id}"),
            Self::Volume(Some(id)) => format!("volume-{id}"),
            Self::Volume(None) => "volume-master".into(),
        }
    }

    fn value(self, s: &Studio) -> Option<f32> {
        let doc = s.song.doc();
        Some(match self {
            Self::Pan(id) => doc.track(id)?.pan(),
            Self::Volume(Some(id)) => doc.track(id)?.volume_db().get(),
            Self::Volume(None) => doc.master().volume_db().get(),
        })
    }

    fn command(self, value: f32) -> Option<EditCommand> {
        Some(match self {
            Self::Pan(track) => EditCommand::SetTrackMix {
                track,
                mix: TrackMix::Pan(value),
            },
            Self::Volume(Some(track)) => EditCommand::SetTrackMix {
                track,
                mix: TrackMix::Volume(Db::new(value)?),
            },
            Self::Volume(None) => EditCommand::SetMasterVolume {
                volume_db: Db::new(value)?,
            },
        })
    }

    fn preview(self, s: &mut Studio, value: f32) {
        let Some(command) = self.command(value) else {
            return;
        };
        match s.song.ctl.preview_mix(&command) {
            Ok(true) => s.pending = s.pending.max(2),
            Ok(false) => {}
            Err(e) => s.notice = e.to_string(),
        }
    }

    fn commit(self, s: &mut Studio, value: f32) {
        s.run(|c| match self {
            Self::Pan(id) => c.set_pan(id, value),
            Self::Volume(Some(id)) => c.set_volume(id, value),
            Self::Volume(None) => c.set_master_volume(value),
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RoutingTarget {
    SendLevel { track: TrackId, index: usize },
    DuckAmount(TrackId),
    DuckAttack(TrackId),
    DuckRelease(TrackId),
}

impl RoutingTarget {
    fn parameter(self) -> Parameter {
        match self {
            Self::SendLevel { .. } => Parameter::SendLevel,
            Self::DuckAmount(_) => Parameter::DuckAmount,
            Self::DuckAttack(_) => Parameter::DuckAttack,
            Self::DuckRelease(_) => Parameter::DuckRelease,
        }
    }

    fn key(self) -> String {
        match self {
            Self::SendLevel { track, index } => format!("send-level-{track}-{index}"),
            Self::DuckAmount(track) => format!("duck-amount-{track}"),
            Self::DuckAttack(track) => format!("duck-attack-{track}"),
            Self::DuckRelease(track) => format!("duck-release-{track}"),
        }
    }

    fn control_key(self) -> String {
        format!("mix-{}", self.key())
    }

    fn value(self, strip: &RoutingStrip) -> Option<f32> {
        Some(match self {
            Self::SendLevel { index, .. } => strip.sends.get(index)?.db,
            Self::DuckAmount(_) => strip.duck.amount_db,
            Self::DuckAttack(_) => strip.duck.attack_ms,
            Self::DuckRelease(_) => strip.duck.release_ms,
        })
    }
}

fn routing_strip(s: &Studio, track: TrackId) -> Option<RoutingStrip> {
    if WORKSPACE {
        return bank::Projection::for_view(s).route(track).cloned();
    }
    s.song
        .ctl
        .mixer_strips()
        .into_iter()
        .find(|strip| strip.track == track)
}

fn input_routing_control(s: &Studio, target: RoutingTarget) -> Option<Control> {
    let strip = routing_strip(
        s,
        match target {
            RoutingTarget::SendLevel { track, .. }
            | RoutingTarget::DuckAmount(track)
            | RoutingTarget::DuckAttack(track)
            | RoutingTarget::DuckRelease(track) => track,
        },
    )?;
    let current = target.value(&strip)?;
    Some(
        s.mix
            .routing_controls
            .borrow()
            .get(&target)
            .cloned()
            .filter(|control| control.active())
            .unwrap_or_else(|| Control::new(target.parameter(), current)),
    )
}

fn display_routing_control(s: &Studio, target: RoutingTarget, current: f32) -> Control {
    if let Some(control) = s
        .mix
        .routing_controls
        .borrow()
        .get(&target)
        .cloned()
        .filter(|control| control.active())
    {
        return control;
    }
    let control = Control::new(target.parameter(), current);
    s.mix
        .routing_controls
        .borrow_mut()
        .insert(target, control.clone());
    control
}

// Drafts can start after a picker opens without changing the document revision.
// Check at submission, before Studio::run can cancel gestures or reindex lanes.
fn routing_block(s: &Studio) -> Option<&'static str> {
    if s.song.ctl.extensions().newer_schema.is_some() {
        return Some("Newer project is read-only");
    }
    if crate::forge::pending(s) || s.forge.replace.is_some() {
        return Some("Finish the Forge edit or print before changing routing");
    }
    #[cfg(all(feature = "manifold-experimental", feature = "workspace-experimental"))]
    let strings_busy = crate::native_part::discovery::busy(s);
    #[cfg(all(
        feature = "manifold-experimental",
        not(feature = "workspace-experimental")
    ))]
    let strings_busy = crate::native_part::draft_pending(s) || crate::native_part::print_pending(s);
    #[cfg(feature = "manifold-experimental")]
    if strings_busy {
        return Some("Finish the Strings edit or print before changing routing");
    }
    None
}

fn routing_allowed(s: &mut Studio) -> bool {
    if let Some(reason) = routing_block(s) {
        s.notice = reason.into();
        return false;
    }
    true
}

fn apply_strip_action(s: &mut Studio, strip: &RoutingStrip, action: Action) -> bool {
    let Some(intent) = strip.intent(action) else {
        return false;
    };
    if !routing_allowed(s) {
        return false;
    }
    s.run(|c| c.apply_mixer_intent(intent));
    s.notice.is_empty()
}

fn commit_routing_control(s: &mut Studio, target: RoutingTarget, value: f32) {
    let track = match target {
        RoutingTarget::SendLevel { track, .. }
        | RoutingTarget::DuckAmount(track)
        | RoutingTarget::DuckAttack(track)
        | RoutingTarget::DuckRelease(track) => track,
    };
    let Some(strip) = routing_strip(s, track) else {
        return;
    };
    match target {
        RoutingTarget::SendLevel { index, .. } => {
            sends::apply(s, &strip, index, sends::Edit::Gain(value));
        }
        RoutingTarget::DuckAmount(_)
        | RoutingTarget::DuckAttack(_)
        | RoutingTarget::DuckRelease(_) => {
            let mut duck = strip.duck;
            match target {
                RoutingTarget::DuckAmount(_) => duck.amount_db = value,
                RoutingTarget::DuckAttack(_) => duck.attack_ms = value,
                RoutingTarget::DuckRelease(_) => duck.release_ms = value,
                RoutingTarget::SendLevel { .. } => unreachable!(),
            }
            apply_strip_action(s, &strip, Action::Duck(duck));
        }
    }
}

fn open_routing_entry(s: &mut Studio, target: RoutingTarget, seed: String, tx: &mut Tx) {
    if s.mix.entry.is_some() || s.mix.routing_entry.is_some() {
        return;
    }
    let send = if let RoutingTarget::SendLevel { track, index } = target {
        let Some(strip) = routing_strip(s, track) else {
            return;
        };
        #[cfg(feature = "workspace-experimental")]
        if !send_entry::begin(s, &strip, index, &seed) {
            return;
        }
        // Exact entry can also originate in the destination popup. Return to
        // the gain column in that case, so Enter edits the same value again.
        s.mix.cursor = Some(MixerStrip::Track(track));
        s.mix.control_row = MixerControlRow::Send(index);
        s.mix.control_column = 1;
        Some(sends::Binding::capture(s, &strip, index))
    } else {
        None
    };
    let mut edit = TextEdit::new(seed);
    edit.anchor = 0;
    edit.focus = edit.text.len();
    s.mix.routing_entry = Some(RoutingEntry {
        target,
        send,
        edit,
        error: None,
        blur_pending: false,
        menu_suspended: false,
    });
    let key = routing_entry_key(target);
    tx.focus(key.clone(), false);
    tx.select_all_text(key);
}

fn handle_routing_change(
    s: &mut Studio,
    target: RoutingTarget,
    change: rizzdaw_rune::controls::Change,
    tx: &mut Tx,
) {
    use rizzdaw_rune::controls::Change;
    match change {
        // Routing has no fast-parameter preview slot. The active Control itself
        // is the local draft; only release/keyboard/wheel completion writes.
        Change::Preview(_) | Change::Restore(_) => {}
        Change::Commit { after, .. } => commit_routing_control(s, target, after),
        Change::Edit(seed) => open_routing_entry(s, target, seed, tx),
    }
}

// winit's positive Y scroll reveals content above (WM_MOUSEWHEEL +120,
// X11 button 4). Rune preserves Y in ticks and pixel deltas, even before
// Shift routing. The shared binding negates it for content motion; mixer
// values should instead increase on wheel-up, just like Page Up.
fn mixer_binding_input(mut input: Input) -> Input {
    if let Input::Wheel { ticks, .. } = &mut input {
        *ticks = -*ticks;
    }
    input
}

fn dispatch_routing_input(s: &mut Studio, target: RoutingTarget, input: Input, tx: &mut Tx) {
    if matches!(input, Input::Down { .. } | Input::Key { .. }) {
        finish_wheel(s, Input::WheelEnd, tx);
    }
    if matches!(input, Input::Down { .. })
        && let RoutingTarget::SendLevel { track, index } = target
    {
        s.mix.cursor = Some(MixerStrip::Track(track));
        s.mix.control_row = MixerControlRow::Send(index);
        s.mix.control_column = 1;
    }
    // Routing rows are denser than the main fader. Keep the console's familiar
    // double-click reset there; exact entry remains the focused Enter gesture.
    let input = if matches!(input, Input::DoubleClick) {
        Input::Reset
    } else {
        input
    };
    let existing = s.mix.routing_controls.borrow().get(&target).cloned();
    if matches!(input, Input::Poll(_)) && !existing.as_ref().is_some_and(Control::active) {
        return;
    }
    if let RoutingTarget::SendLevel { track, index } = target {
        if existing.as_ref().is_some_and(Control::active) {
            let binding = s.mix.sends.gestures.get(&target);
            let valid = binding.is_some_and(|binding| binding.current(s));
            let refreshed = if valid {
                None
            } else {
                binding.and_then(|binding| {
                    routing_strip(s, track).and_then(|strip| binding.refreshed(s, &strip, index))
                })
            };
            if let Some(binding) = refreshed {
                s.mix.sends.gestures.insert(target, binding);
            } else if !valid {
                s.mix.sends.gestures.remove(&target);
                s.mix.routing_controls.borrow_mut().remove(&target);
                s.notice = sends::STALE.into();
                return;
            }
        } else {
            let Some(strip) = routing_strip(s, track) else {
                return;
            };
            let binding = sends::Binding::capture(s, &strip, index);
            s.mix.sends.gestures.insert(target, binding);
        }
    }
    let mut control = match existing.filter(|control| control.active()) {
        Some(control) => control,
        None => {
            let Some(control) = input_routing_control(s, target) else {
                return;
            };
            control
        }
    };
    let mut changes = Vec::new();
    control.input(input, |change| changes.push(change));
    if !control.active() {
        s.mix.sends.gestures.remove(&target);
    }
    s.mix.routing_controls.borrow_mut().insert(target, control);
    for change in changes {
        handle_routing_change(s, target, change, tx);
    }
}

fn input_control(s: &Studio, target: Target) -> Control {
    let current = target
        .value(s)
        .unwrap_or_else(|| target.parameter().reset_value());
    s.mix
        .controls
        .borrow()
        .get(&target)
        .cloned()
        .filter(|control| control.active())
        .unwrap_or_else(|| Control::new(target.parameter(), current))
}

fn display_control(s: &Studio, target: Target, current: f32) -> Control {
    if let Some(control) = s
        .mix
        .controls
        .borrow()
        .get(&target)
        .cloned()
        .filter(|control| control.active())
    {
        return control;
    }
    let control = Control::new(target.parameter(), current);
    s.mix.controls.borrow_mut().insert(target, control.clone());
    control
}

fn open_entry(s: &mut Studio, target: Target, seed: String, tx: &mut Tx) {
    if s.mix.routing_entry.is_some() || s.mix.popup.is_some() || target.value(s).is_none() {
        return;
    }
    let mut edit = TextEdit::new(seed);
    edit.anchor = 0;
    edit.focus = edit.text.len();
    s.mix.entry = Some(Entry {
        target,
        binding: precision::Binding::capture(s, target),
        edit,
        error: None,
        blur_pending: false,
        menu_suspended: false,
    });
    let key = entry_key(target);
    tx.focus(key.clone(), false);
    tx.select_all_text(key);
}

pub(crate) fn exact_entry_open(s: &Studio) -> bool {
    s.mix.entry.is_some() || s.mix.routing_entry.is_some()
}

pub(crate) fn discard_exact_entries(s: &mut Studio) {
    s.mix.entry = None;
    s.mix.routing_entry = None;
    #[cfg(feature = "workspace-experimental")]
    {
        s.mix.send_entry.ui.active = false;
    }
}

fn cancel_precision_entry(s: &mut Studio, tx: &mut Tx) {
    s.mix.entry = None;
    tx.focus("mix-bank", WORKSPACE);
}

fn capture_precision_entry_key(
    s: &mut Studio,
    target: Target,
    event: &rune::KeyEvent,
    tx: &mut Tx,
) -> bool {
    match event.key {
        Key::Escape => {
            cancel_precision_entry(s, tx);
            true
        }
        Key::Enter => {
            submit_entry(s, target, tx);
            true
        }
        Key::Modifier { .. } | Key::Media(_) => false,
        _ => {
            if let Some(entry) = s.mix.entry.as_mut() {
                entry.edit.key_in_on(event, None, tx.key_platform());
            }
            tx.focus(entry_key(target), false);
            tx.instant();
            true
        }
    }
}

#[cfg(feature = "workspace-experimental")]
fn active_send_generation(s: &Studio, target: RoutingTarget) -> Option<u64> {
    (matches!(target, RoutingTarget::SendLevel { .. }) && s.mix.send_entry.ui.active)
        .then_some(s.mix.send_entry.ui.session_seq)
}

#[cfg(not(feature = "workspace-experimental"))]
fn active_send_generation(_s: &Studio, _target: RoutingTarget) -> Option<u64> {
    None
}

fn cancel_routing_entry(s: &mut Studio, target: RoutingTarget, tx: &mut Tx) {
    let send_generation = active_send_generation(s, target);
    let mut send_finished = false;
    #[cfg(feature = "workspace-experimental")]
    if let Some(generation) = send_generation {
        send_entry::finish(s, target, generation, send_entry::Finish::Escape, tx);
        send_finished = true;
    }
    if !send_finished {
        if s.mix
            .routing_entry
            .as_ref()
            .is_some_and(|entry| entry.target == target)
        {
            s.mix.routing_entry = None;
        }
        tx.focus(routing_entry_focus_key(target), false);
    }
}

pub(crate) fn cancel_exact_entry(s: &mut Studio, tx: &mut Tx) -> bool {
    if !exact_entry_open(s) {
        return false;
    }
    if s.mix.entry.is_some() {
        cancel_precision_entry(s, tx);
        return true;
    }
    if let Some(target) = s.mix.routing_entry.as_ref().map(|entry| entry.target) {
        cancel_routing_entry(s, target, tx);
        return true;
    }
    false
}

fn capture_routing_entry_key(
    s: &mut Studio,
    target: RoutingTarget,
    event: &rune::KeyEvent,
    tx: &mut Tx,
) -> bool {
    let send_generation = active_send_generation(s, target);
    match event.key {
        Key::Escape => {
            cancel_routing_entry(s, target, tx);
            true
        }
        Key::Enter => {
            let mut send_finished = false;
            #[cfg(feature = "workspace-experimental")]
            if let Some(generation) = send_generation {
                send_entry::finish(s, target, generation, send_entry::Finish::Submit, tx);
                send_finished = true;
            }
            if !send_finished {
                submit_routing_entry(s, target, tx);
            }
            true
        }
        Key::Modifier { .. } | Key::Media(_) => false,
        _ => {
            let mut used_send_draft = false;
            #[cfg(feature = "workspace-experimental")]
            if send_generation.is_some() {
                let before = s.mix.send_entry.ui.draft.text.clone();
                s.mix
                    .send_entry
                    .ui
                    .draft
                    .key_in_on(event, None, tx.key_platform());
                if s.mix.send_entry.ui.draft.text != before {
                    send_entry::clear_error(s);
                }
                used_send_draft = true;
            }
            if !used_send_draft && let Some(entry) = s.mix.routing_entry.as_mut() {
                entry.edit.key_in_on(event, None, tx.key_platform());
            }
            tx.focus(routing_entry_key(target), false);
            tx.instant();
            true
        }
    }
}

pub(crate) fn capture_entry_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if tx.text_focused() {
        return false;
    }
    if let Some(target) = s.mix.entry.as_ref().map(|entry| entry.target) {
        return capture_precision_entry_key(s, target, event, tx);
    }
    if let Some(target) = s.mix.routing_entry.as_ref().map(|entry| entry.target) {
        return capture_routing_entry_key(s, target, event, tx);
    }
    false
}

fn handle_change(
    s: &mut Studio,
    target: Target,
    change: rizzdaw_rune::controls::Change,
    tx: &mut Tx,
) {
    use rizzdaw_rune::controls::Change;
    match change {
        Change::Preview(value) | Change::Restore(value) => target.preview(s, value),
        Change::Commit { after, .. } => target.commit(s, after),
        Change::Edit(seed) => open_entry(s, target, seed, tx),
    }
}

fn pan_unavailable(s: &Studio) -> bool {
    s.lost
        || s.frame
            .as_ref()
            .is_some_and(|f| f.device_lost || f.status.fault_reset)
}

fn dispatch_input(s: &mut Studio, target: Target, input: Input, tx: &mut Tx) {
    // Publishing a wheel burst calls Studio::run, which cancels active drafts.
    // Publish it before installing the next drag or held-key gesture.
    if matches!(input, Input::Down { .. } | Input::Key { .. }) {
        finish_wheel(s, Input::WheelEnd, tx);
    }
    let existing = s.mix.controls.borrow().get(&target).cloned();
    // Roving keys and assistive actions bypass pointer hit testing. If audio
    // disappears mid-gesture, let its existing owner restore the preview.
    let input = if matches!(target, Target::Pan(_)) && pan_unavailable(s) {
        if !existing.as_ref().is_some_and(Control::active) {
            return;
        }
        Input::Cancel
    } else {
        input
    };
    // A drag may never produce a click. Move the grid cursor at grab time,
    // even when the pointer will be released outside this strip.
    if matches!(input, Input::Down { .. }) {
        let (strip, row) = match target {
            Target::Pan(id) => (MixerStrip::Track(id), MixerControlRow::Pan),
            Target::Volume(id) => (
                id.map_or(MixerStrip::Master, MixerStrip::Track),
                MixerControlRow::Volume,
            ),
        };
        s.mix.cursor = Some(strip);
        s.mix.control_row = row;
        s.mix.control_column = 0;
    }
    // The console contract uses double-click as reset on both faders and pan.
    // Exact fader entry remains available from Enter or the numeric readout.
    let input = if target.parameter() == Parameter::Volume && matches!(input, Input::DoubleClick) {
        Input::Reset
    } else {
        input
    };
    if matches!(input, Input::Poll(_)) && !existing.as_ref().is_some_and(Control::active) {
        return;
    }
    let mut control = existing
        .filter(|control| control.active())
        .unwrap_or_else(|| input_control(s, target));
    let mut changes = Vec::new();
    control.input(input, |change| changes.push(change));
    s.mix.controls.borrow_mut().insert(target, control);
    for change in changes {
        // Subtracting two window coordinates can leave a few ulps when
        // landing exactly on the painted reference. Resolve only that residue
        // on release; never quantize the accumulator, text or wheel steps.
        if matches!(input, Input::Drag { released: true, .. })
            && let rizzdaw_rune::controls::Change::Commit { before, after } = change
        {
            let epsilon = match target {
                Target::Volume(_) => 0.0001,
                Target::Pan(_) => 0.000001,
            };
            if after.abs() < epsilon && (before == 0. || before.abs() >= epsilon) {
                if before == 0. {
                    target.preview(s, before);
                } else {
                    target.commit(s, 0.);
                }
                continue;
            }
        }
        handle_change(s, target, change, tx);
    }
}

/// Roll back transient fast-parameter previews before an external document edit
/// such as undo. Committing gestures have already cleared their active source,
/// so this is a no-op for the edit they are in the middle of publishing.
pub fn cancel_gestures(s: &mut Studio) {
    s.mix.page_owner = None;
    s.mix.wheel_owner = None;
    s.mix.sends.gestures.clear();
    #[cfg(feature = "workspace-experimental")]
    s.mix.navigator.dismiss();
    let active: Vec<_> = s
        .mix
        .controls
        .borrow()
        .iter()
        .filter_map(|(&target, control)| control.active().then_some(target))
        .collect();
    for target in active {
        let Some(mut control) = s.mix.controls.borrow().get(&target).cloned() else {
            continue;
        };
        let mut restores = Vec::new();
        control.input(Input::Cancel, |change| {
            if let rizzdaw_rune::controls::Change::Restore(value) = change {
                restores.push(value);
            }
        });
        s.mix.controls.borrow_mut().insert(target, control);
        for value in restores {
            target.preview(s, value);
        }
    }
    let routing_active: Vec<_> = s
        .mix
        .routing_controls
        .borrow()
        .iter()
        .filter_map(|(&target, control)| control.active().then_some(target))
        .collect();
    for target in routing_active {
        let Some(mut control) = s.mix.routing_controls.borrow().get(&target).cloned() else {
            continue;
        };
        control.input(Input::Cancel, |_| {});
        s.mix.routing_controls.borrow_mut().insert(target, control);
    }
}

/// Finish idle wheel bursts. Rune wakes this poll from the control adapter.
fn discard_routing_entry_draft(s: &mut Studio, tx: &mut Tx) {
    #[cfg(feature = "workspace-experimental")]
    if s.mix.send_entry.ui.active {
        if let Some(entry) = s.mix.routing_entry.as_ref() {
            let target = entry.target;
            let generation = s.mix.send_entry.ui.session_seq;
            send_entry::finish(s, target, generation, send_entry::Finish::Blur, tx);
        }
    } else {
        s.mix.routing_entry = None;
    }
    #[cfg(not(feature = "workspace-experimental"))]
    {
        s.mix.routing_entry = None;
    }
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let stale_group = group::discard_stale(s, tx);
    #[cfg(feature = "workspace-experimental")]
    let stale_popup = match s.mix.popup {
        Some(RoutingPopup::Insert(binding)) => !binding.current(s),
        Some(RoutingPopup::Routes(owner)) => !owner.current(s),
        _ => false,
    };
    #[cfg(feature = "workspace-experimental")]
    if stale_popup {
        close_routing_popup(s, tx, true);
    }
    let stale_entry = s
        .mix
        .entry
        .as_ref()
        .is_some_and(|entry| !entry.binding.current(s));
    let rebound = if stale_entry {
        s.mix
            .entry
            .as_ref()
            .and_then(|entry| entry.binding.refreshed(s, entry.target))
    } else {
        None
    };
    if stale_entry {
        if let (Some(entry), Some(binding)) = (s.mix.entry.as_mut(), rebound) {
            entry.binding = binding;
        } else {
            precision::discard_stale(s, tx);
        }
    }
    if matches!(s.mix.popup, Some(RoutingPopup::Send { .. }))
        && s.mix
            .sends
            .picker
            .as_ref()
            .is_none_or(|binding| !binding.current(s))
    {
        close_routing_popup(s, tx, true);
    }
    let mut send_refresh = None;
    let mut stale_routing_entry = false;
    if let Some(entry) = s.mix.routing_entry.as_ref()
        && let Some(binding) = entry.send.as_ref()
        && !binding.current(s)
    {
        let refreshed = match entry.target {
            RoutingTarget::SendLevel { track, index } => {
                routing_strip(s, track).and_then(|strip| binding.draft_refreshed(s, &strip, index))
            }
            _ => None,
        };
        if let Some(binding) = refreshed {
            send_refresh = Some(binding);
        } else {
            stale_routing_entry = true;
        }
    }
    if let Some(binding) = send_refresh {
        if let Some(entry) = s.mix.routing_entry.as_mut() {
            entry.send = Some(binding);
        }
    } else if stale_routing_entry {
        #[cfg(feature = "workspace-experimental")]
        {
            s.mix.send_entry.ui.active = false;
        }
        s.mix.routing_entry = None;
        s.notice = sends::STALE.into();
        tx.focus("mix-bank", false);
        tx.instant();
    }
    let menu_transient = menu_focus_transient(s);
    let restore_safe = menu_focus_restore_safe(s);
    let mut discard_precision = false;
    if let Some(entry) = s.mix.entry.as_mut()
        && entry.blur_pending
    {
        if menu_transient {
            entry.blur_pending = false;
            entry.menu_suspended = true;
        } else {
            // Menu activation reaches the text blur before the menu-open
            // command. One poll later the state is authoritative; an ordinary
            // outside click still cancels the draft exactly as before.
            discard_precision = true;
        }
    }
    if discard_precision {
        s.mix.entry = None;
    }
    let mut restore_entry = None;
    let mut discard_suspended_precision = false;
    if let Some(entry) = s.mix.entry.as_mut()
        && entry.menu_suspended
        && !menu_transient
    {
        if restore_safe {
            entry.menu_suspended = false;
            restore_entry = Some(entry_key(entry.target));
        } else {
            discard_suspended_precision = true;
        }
    }
    if discard_suspended_precision {
        s.mix.entry = None;
    }
    if let Some(key) = restore_entry {
        tx.focus(key, false);
        tx.instant();
    }
    let mut discard_routing = false;
    if let Some(entry) = s.mix.routing_entry.as_mut()
        && entry.blur_pending
    {
        if menu_transient {
            entry.blur_pending = false;
            entry.menu_suspended = true;
        } else {
            discard_routing = true;
        }
    }
    if discard_routing {
        discard_routing_entry_draft(s, tx);
    }
    let mut restore_routing_entry = None;
    let mut discard_suspended_routing = false;
    if let Some(entry) = s.mix.routing_entry.as_mut()
        && entry.menu_suspended
        && !menu_transient
    {
        if restore_safe {
            entry.menu_suspended = false;
            restore_routing_entry = Some(routing_entry_key(entry.target));
        } else {
            discard_suspended_routing = true;
        }
    }
    if discard_suspended_routing {
        discard_routing_entry_draft(s, tx);
    }
    if let Some(key) = restore_routing_entry {
        tx.focus(key, false);
        tx.instant();
    }
    let now = tx.clock();
    let active: Vec<_> = s
        .mix
        .controls
        .borrow()
        .iter()
        .filter_map(|(&target, control)| control.active().then_some(target))
        .collect();
    let routing_active: Vec<_> = s
        .mix
        .routing_controls
        .borrow()
        .iter()
        .filter_map(|(&target, control)| control.active().then_some(target))
        .collect();
    let had_active = stale_group || stale_entry || !active.is_empty() || !routing_active.is_empty();
    for target in active {
        dispatch_input(s, target, Input::Poll(now), tx);
    }
    for target in routing_active {
        dispatch_routing_input(s, target, Input::Poll(now), tx);
    }
    if s.mix.wheel_owner.is_some_and(|(_, due)| now >= due) {
        s.mix.wheel_owner = None;
    }
    #[cfg(feature = "workspace-experimental")]
    let had_active = s.mix.history.take_repaint() || stale_popup || had_active;
    had_active
}

fn entry_key(target: Target) -> String {
    format!("mix-entry-{}", target.key())
}

fn submit_entry(s: &mut Studio, target: Target, tx: &mut Tx) {
    let Some(mut entry) = s.mix.entry.take() else {
        return;
    };
    if entry.target != target {
        s.mix.entry = Some(entry);
        return;
    }
    if !entry.binding.current(s) {
        if let Some(binding) = entry.binding.refreshed(s, target) {
            entry.binding = binding;
        } else {
            precision::discard_stale(s, tx);
            return;
        }
    }
    if matches!(target, Target::Pan(_)) && pan_unavailable(s) {
        s.mix.entry = Some(entry);
        s.notice = PAN_OFFLINE.into();
        tx.focus(entry_key(target), false);
        return;
    }
    let mut control = input_control(s, target);
    let mut changes = Vec::new();
    let result = control.submit(&entry.edit.text, |change| changes.push(change));
    s.mix.controls.borrow_mut().insert(target, control);
    match result {
        Ok(()) => {
            for change in changes {
                handle_change(s, target, change, tx);
            }
            tx.focus("mix-bank", WORKSPACE);
        }
        Err(error) => {
            s.notice = match error {
                EntryError::Invalid | EntryError::OutsideRange
                    if matches!(target, Target::Pan(_)) =>
                {
                    "Pan: enter -1 to +1, 25L, 25R or C for centre".into()
                }
                EntryError::Invalid => "Enter a number with an optional unit".into(),
                EntryError::OutsideRange => "Value is outside the control range".into(),
                EntryError::Busy => "Finish the active adjustment first".into(),
            };
            s.mix.entry = Some(Entry {
                error: Some(error),
                ..entry
            });
            tx.focus(entry_key(target), false);
        }
    }
}

fn routing_entry_key(target: RoutingTarget) -> String {
    format!("mix-entry-routing-{}", target.key())
}

/// Where keyboard focus belongs when a routing exact-entry field closes: the
/// duck detector sliders are standalone focusable controls inside their popup,
/// so focus returns to the slider that opened the entry. Send levels are roving
/// items of the `mix-bank` composite — never independently focusable — so focus
/// returns to the composite itself.
fn routing_entry_focus_key(target: RoutingTarget) -> String {
    match target {
        RoutingTarget::SendLevel { .. } => "mix-bank".into(),
        _ => target.control_key(),
    }
}

fn submit_routing_entry(s: &mut Studio, target: RoutingTarget, tx: &mut Tx) {
    let Some(mut entry) = s.mix.routing_entry.take() else {
        return;
    };
    if entry.target != target {
        s.mix.routing_entry = Some(entry);
        return;
    }
    let mut send_refresh = None;
    let mut stale_send = false;
    if let Some(binding) = entry.send.as_ref()
        && !binding.current(s)
    {
        let refreshed = match target {
            RoutingTarget::SendLevel { track, index } => {
                routing_strip(s, track).and_then(|strip| binding.draft_refreshed(s, &strip, index))
            }
            _ => None,
        };
        if let Some(binding) = refreshed {
            send_refresh = Some(binding);
        } else {
            stale_send = true;
        }
    }
    if let Some(binding) = send_refresh {
        entry.send = Some(binding);
    } else if stale_send {
        s.notice = sends::STALE.into();
        tx.focus("mix-bank", false);
        return;
    }
    let Some(mut control) = input_routing_control(s, target) else {
        s.notice = "Mixer changed · select the value again".into();
        tx.focus("mix-bank", false);
        return;
    };
    let mut changes = Vec::new();
    let result = control.submit(&entry.edit.text, |change| changes.push(change));
    s.mix.routing_controls.borrow_mut().insert(target, control);
    match result {
        Ok(()) => {
            for change in changes {
                handle_routing_change(s, target, change, tx);
            }
            tx.focus(routing_entry_focus_key(target), false);
        }
        Err(error) => {
            s.notice = match error {
                EntryError::Invalid => "Enter a number with an optional unit".into(),
                EntryError::OutsideRange => "Value is outside the control range".into(),
                EntryError::Busy => "Finish the active adjustment first".into(),
            };
            s.mix.routing_entry = Some(RoutingEntry {
                error: Some(error),
                ..entry
            });
            tx.focus(routing_entry_key(target), false);
        }
    }
}

fn routing_input_face(
    edit: &TextEdit,
    target: RoutingTarget,
    width: f32,
    height: f32,
    label: String,
    error: Option<&str>,
    t: Tokens,
) -> El {
    rune::text_input(edit, SMALL_NUMBER)
        .key(routing_entry_key(target))
        .label(label)
        .single_line()
        .size(width, height)
        .padding(3.0)
        .color(t.text)
        .fill(t.background)
        .radius(3.0)
        .border(1.0, if error.is_some() { t.danger } else { t.accent })
        .focus_ring(2.0, 1.0, if error.is_some() { t.danger } else { t.text })
        .help(
            error
                .unwrap_or("Type a value and press Enter. Units dB and ms are optional.")
                .to_owned(),
        )
}

fn routing_entry_field(
    s: &Studio,
    target: RoutingTarget,
    width: f32,
    height: f32,
    label: String,
    t: Tokens,
) -> Option<El> {
    let entry = s
        .mix
        .routing_entry
        .as_ref()
        .filter(|entry| entry.target == target)?;
    let error = entry
        .error
        .map(|_| "Invalid or out-of-range value. Correct it, or press Escape to cancel.");
    let field = routing_input_face(&entry.edit, target, width, height, label, error, t)
        // Shared-window close can retire the draft before Rune finishes focus sync.
        .on_edit_opt(move |s: &mut Studio| {
            s.mix
                .routing_entry
                .as_mut()
                .filter(|entry| entry.target == target)
                .map(|entry| &mut entry.edit)
        })
        .on_submit(move |s: &mut Studio, tx: &mut Tx| submit_routing_entry(s, target, tx))
        .on_focus_change(move |s: &mut Studio, focused, _| {
            if !s
                .mix
                .routing_entry
                .as_ref()
                .is_some_and(|entry| entry.target == target)
            {
                return;
            }
            if let Some(entry) = s.mix.routing_entry.as_mut() {
                if focused {
                    entry.blur_pending = false;
                    entry.menu_suspended = false;
                } else {
                    entry.blur_pending = true;
                }
            }
        })
        .on_key_preview(move |s: &mut Studio, event, tx: &mut Tx| {
            if event.key == Key::Escape {
                if s.mix
                    .routing_entry
                    .as_ref()
                    .is_some_and(|entry| entry.target == target)
                {
                    s.mix.routing_entry = None;
                    tx.focus(routing_entry_focus_key(target), false);
                }
                true
            } else {
                false
            }
        });
    Some(field)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WidthMode {
    Narrow,
    Standard,
    Expanded,
}

impl WidthMode {
    fn strip_width(self) -> f32 {
        match self {
            Self::Narrow => 104.0,
            Self::Standard => 128.0,
            Self::Expanded => 156.0,
        }
    }
}

fn width_mode(view_width: f32) -> WidthMode {
    if view_width < 1180.0 {
        WidthMode::Narrow
    } else if view_width < 1700.0 {
        WidthMode::Standard
    } else {
        WidthMode::Expanded
    }
}

fn strip_width(mode: WidthMode, view_width: f32, count: usize, inset: f32) -> f32 {
    let base = mode.strip_width();
    if WORKSPACE && count <= MAX_FLEX_SLOTS {
        // Share spare room across a small bank. Keep six slots even in a
        // smaller project so the first few additions don't move the faders.
        // Whole-point pitches keep repeated rulers on the same pixel grid.
        let room = view_width - master_width(base, mode) - BANK_GUTTER - 2. * inset;
        return (room / count.max(MIN_BANK_SLOTS) as f32)
            .floor()
            .clamp(base, 264.);
    }
    if mode != WidthMode::Expanded {
        return base;
    }
    // In the expanded mode, distribute otherwise empty console surface across
    // the mounted strips. The pinned master is capped at 200 points; widening
    // the channels themselves is more useful than adding empty master chrome.
    // Many-channel projects remain at the dense expanded floor and scroll
    // instead of shrinking below legible geometry.
    let fill = (view_width - 200.0 - BANK_GUTTER - 2.0 * inset) / count.max(1) as f32;
    let ceiling = (184. + (view_width - 1920.).max(0.) / 16.).min(224.);
    fill.clamp(base, ceiling).floor()
}

#[derive(Clone, Copy, Debug)]
struct Geometry {
    width: f32,
    fader_top: f32,
    fader_bottom: f32,
    sections: Sections,
    fader_x: f32,
    cap_w: f32,
    cap_h: f32,
    meter_x: f32,
    meter_w: f32,
    meter_gap: f32,
    meter_label_x: f32,
    button_w: f32,
    button_x: f32,
    button_gap: f32,
}

impl Geometry {
    #[cfg(test)]
    fn new(width: f32, height: f32, master: bool) -> Self {
        Self::routed(width, height, master, 0.0)
    }

    fn routed(width: f32, height: f32, master: bool, routing_height: f32) -> Self {
        let narrow = width < 120.0;
        let expanded = width >= 145.0;
        let cap_w: f32 = if width >= 220. {
            50.
        } else if !master && width >= 180. {
            42.
        } else if narrow {
            30.0
        } else if expanded {
            38.0
        } else {
            34.0
        } + if master { 4.0 } else { 0.0 };
        let cap_h = if master { 21.0 } else { 19.0 };
        let meter_gap = if master { 4.0 } else { 2.0 };
        let (fader_x, meter_x, meter_w) = {
            // Centre the two rulers as one unit. Reserve three digits on
            // each outside edge and keep the grip clear of both stereo lanes.
            let gap = if narrow { 5.0 } else { (width * 0.075).round() };
            let grip = cap_w * 0.5;
            let left = if narrow { grip } else { grip.max(19.) } + 3. + 18.;
            let right = grip + gap + meter_gap + 4. + 18.;
            let room = width - left - right;
            let lane = ((room - 12.) * 0.5).floor().min(if width >= 220. {
                22.
            } else if master {
                20.
            } else {
                18.
            });
            let x = left + ((room - 2. * lane) * 0.5).floor();
            (x, x + grip + gap, lane)
        };
        let meter_label_x = meter_x + meter_w * 2.0 + meter_gap + 4.0;
        let button_gap = 4.0;
        let button_w = ((width - 16.0 - button_gap) * 0.5).min(if WORKSPACE { 102. } else { 68. });
        let button_x = (width - (button_w * 2.0 + button_gap)) / 2.0;
        let sections = Sections::for_height(height);
        let fader_top = sections.fader_top + routing_height.max(0.0);
        // The fader must never reach past the bottom rows: when the strip is
        // shorter than the useful minimum the travel compresses toward zero
        // instead of overflowing into the readout and peak rows. Routing
        // collapses first (see routing_layout), so this point is only reached
        // in genuinely degenerate heights.
        let fader_bottom = (height - sections.bottom_h).max(fader_top);
        // Leave space for the entire cap above +6 and below silence, and
        // for L/R outside the measured area. The hit area and both maps
        // consume this same travel, including on dense bottom-slot panels.
        let (fader_top, fader_bottom) = if fader_bottom - fader_top >= 24.0 {
            let head = if routing_height > 0.0 {
                ROUTED_HEAD
            } else {
                2.0
            };
            (fader_top + head, fader_bottom - FADER_FOOT)
        } else {
            (fader_top, fader_bottom)
        };
        Self {
            width,
            fader_top,
            fader_bottom,
            sections,
            fader_x,
            cap_w,
            cap_h,
            meter_x,
            meter_w,
            meter_gap,
            meter_label_x,
            button_w,
            button_x,
            button_gap,
        }
    }

    fn travel(self) -> f32 {
        (self.fader_bottom - self.fader_top).max(1.0)
    }

    fn fader_hit_width(self) -> f32 {
        // Grow sideways into spare space without touching the stereo lanes.
        // Keep height exactly equal to the travel sampled by Input::Down.
        (self.cap_w + 24.).min(2. * (self.meter_x - self.fader_x - 1.))
    }

    fn meter_pair_w(self) -> f32 {
        self.meter_w * 2.0 + self.meter_gap
    }

    fn name_width(self, badge: bool) -> f32 {
        let right = if badge { BADGE_RIGHT + 4. } else { 6. };
        (self.width - NAME_X - right).max(24.)
    }
}

#[derive(Clone, Copy, Debug)]
struct RoutingLayout {
    visible: usize,
    row_h: f32,
    gap: f32,
    output_h: f32,
    content_height: f32,
    viewport_height: f32,
}

impl RoutingLayout {
    fn new(visible: usize, height: f32) -> Self {
        let budget = routing_budget(height);
        // With room for output, one send and both pinned actions, keep the
        // destination visible even as the sends scroll. Short panels retain
        // the original three-row minimum and the same fader travel.
        let roomy = WORKSPACE && budget >= 112.;
        let (row_h, gap) = if roomy {
            (24., 4.)
        } else {
            (ROUTE_ROW_H, ROUTE_GAP)
        };
        let output_h = if roomy { row_h + gap } else { 0. };
        let content_height = if visible == 0 {
            0.
        } else {
            visible as f32 * (row_h + gap) - gap + ROUTE_PAD
        };
        let pinned = 2. * (row_h + gap);
        let natural = output_h + content_height + pinned;
        Self {
            visible,
            row_h,
            gap,
            output_h,
            content_height,
            viewport_height: natural.min(budget),
        }
    }
}

fn routing_layout(strip: &RoutingStrip, expanded: bool, strip_height: f32) -> RoutingLayout {
    RoutingLayout::new(strip.visible(expanded), strip_height)
}

fn routing_budget(strip_height: f32) -> f32 {
    let sections = Sections::for_height(strip_height);
    let available = strip_height - sections.bottom_h - sections.fader_top - MIN_FADER_SPACE;
    // The bottom-slot mixer can be shorter than the console's minimum useful
    // routing block. Hide routing there rather than overlapping the pinned
    // rows or stealing the last of the fader travel; the full-page mixer keeps
    // the complete control set.
    let minimum = ROUTE_ROW_H * 3.0 + ROUTE_GAP * 2.0 + ROUTE_PAD;
    if available < minimum { 0.0 } else { available }
}

fn compact_db(db: f32) -> String {
    if db.abs() >= 10.0 {
        format!("{db:+.0}")
    } else {
        format!("{db:+.1}")
    }
}

fn send_target_key(track: TrackId, index: usize) -> String {
    format!("mix-send-target-{track}-{index}")
}

fn duck_row_key(track: TrackId) -> String {
    format!("mix-duck-{track}")
}

fn track_label(entries: &[(TrackId, String)], id: TrackId) -> Option<&str> {
    entries
        .iter()
        .find(|(entry, _)| *entry == id)
        .map(|(_, name)| name.as_str())
}

// Keep duplicate destinations distinct even when the end of the name fades.
// Use the mixer channel number, never the search result or scroll position.
fn send_choice_label(s: &Studio, strip: &RoutingStrip, target: TrackId, name: &str) -> String {
    if strip
        .destinations
        .iter()
        .any(|(id, other)| *id != target && other == name)
        && let Some(index) = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|track| track.id() == target)
    {
        return format!("{:02}  {name}", index + 1);
    }
    name.to_owned()
}

fn fader_position(db: f32) -> f32 {
    Control::new(Parameter::Volume, db).position()
}

fn fader_y(db: f32, top: f32, travel: f32) -> f32 {
    top + (1.0 - fader_position(db)) * travel
}

fn meter_fraction(db: f32) -> f32 {
    ((db.clamp(-60.0, 6.0) + 60.0) / 66.0).clamp(0.0, 1.0)
}

fn meter_y(db: f32, top: f32, height: f32) -> f32 {
    top + (1.0 - meter_fraction(db)) * height
}

fn pan_width(width: f32) -> f32 {
    // Reserve at least 47 points for the separately editable signed value.
    (width * 0.58).round().min(width - 64.)
}

fn paint_pan(mut shape: Shape, pan: f32, width: f32, t: Tokens) -> Shape {
    let face = pan_width(width);
    let cx = 5. + face * 0.5;
    let cy = PAN_Y + PAN_H * 0.5;
    let span = face * 0.5 - 8.;
    let x = cx + pan * span;
    let ink = if pan == 0. { t.text } else { t.accent };
    shape = shape.rounded_rect(
        [cx - span - 2., cy - 3., span * 2. + 4., 6.],
        3.,
        t.background,
    );
    for side in [-1., -0.5, 0.5, 1.] {
        let h = if side == -1. || side == 1. { 10. } else { 5. };
        shape = shape.rect([cx + side * span - 0.5, cy - h * 0.5, 1., h], t.secondary);
    }
    // Keep the centre visible on both sides of the moving thumb.
    shape = shape.rect([cx - 1., cy - 13., 2., 26.], t.secondary);
    if x != cx {
        shape = shape.rect([cx.min(x), cy - 1.5, (x - cx).abs(), 3.], ink);
    }
    shape
        .rounded_rect([x - 5., cy - 10., 10., 20.], 3., t.background)
        .rounded_rect([x - 4., cy - 9., 8., 18.], 2., ink)
        .rect([x - 1., cy - 6., 2., 12.], t.background)
}

fn paint_fader(mut shape: Shape, g: Geometry, volume: &Control, color: Color, t: Tokens) -> Shape {
    let top = g.fader_top;
    let bottom = g.fader_bottom;
    let travel = g.travel();
    let x = g.fader_x;
    let edge = if volume.active() { t.accent } else { t.stroke };
    shape = shape.rounded_rect([x - 5., top - 1., 10., travel + 2.], 5., edge);
    shape = shape.rounded_rect([x - 3.5, top, 7.0, travel], 3.5, t.background);
    if travel > 4.0 {
        shape = shape.rect([x - 0.5, top + 2.0, 1.0, travel - 4.0], t.stroke.alpha(0.7));
    }
    let y = fader_y(volume.value(), top, travel);
    if y + g.cap_h * 0.35 < bottom - 2.0 {
        shape = shape.line(
            [x, y + g.cap_h * 0.35],
            [x, bottom - 2.0],
            3.5,
            LineCap::Round,
            color.alpha(0.92),
        );
    }
    let cap_x = x - g.cap_w / 2.0;
    let cap_y = y - g.cap_h / 2.0;
    shape = shape.rounded_rect(
        [cap_x + 1.0, cap_y + 2.0, g.cap_w, g.cap_h],
        4.0,
        Color::BLACK.alpha(0.32),
    );
    shape = shape.rounded_rect([cap_x, cap_y, g.cap_w, g.cap_h], 4.0, edge);
    shape = shape.rounded_rect(
        [cap_x + 1.0, cap_y + 1.0, g.cap_w - 2.0, g.cap_h - 2.0],
        3.0,
        t.text,
    );
    // Put the grip texture perpendicular to the scale. Only the index line
    // spans the cap, with both ends meeting the unity mark at exactly 0 dB.
    shape = shape
        .rounded_rect(
            [cap_x + 1., y, g.cap_w - 2., g.cap_h * 0.5 - 1.],
            3.,
            t.text.mix(t.secondary, 0.52),
        )
        .rect([cap_x + 3., cap_y + 2., g.cap_w - 6., 3.], color);
    for dx in [-8., -4., 0., 4., 8.] {
        shape = shape.rect([x + dx - 0.5, y + 3., 1., 4.], t.background.alpha(0.5));
    }
    let index = if volume.value() == 0. {
        t.accent
    } else {
        t.background
    };
    shape
        .rect([cap_x, y - 1., g.cap_w, 2.], t.background)
        .rect([cap_x, y - 2., 4., 4.], index)
        .rect([cap_x + g.cap_w - 4., y - 2., 4., 4.], index)
}

fn paint_meter_level(
    mut shape: Shape,
    g: Geometry,
    side: usize,
    db: f32,
    alpha: f32,
    inset: f32,
    t: Tokens,
) -> Shape {
    let x = g.meter_x + side as f32 * (g.meter_w + g.meter_gap);
    let width = g.meter_w;
    let top = g.fader_top;
    let height = g.travel();
    let bottom = top + height;
    for (lo, hi, color) in [
        (-60.0, -12.0, t.accent),
        (-12.0, 0.0, t.warning),
        (0.0, 6.0, t.danger),
    ] {
        if db <= lo {
            continue;
        }
        let y_top = meter_y(db.min(hi), top, height);
        let y_bottom = if lo <= -60.0 {
            bottom
        } else {
            meter_y(lo, top, height)
        };
        if y_bottom > y_top {
            shape = shape.rect(
                [
                    x + inset,
                    y_top,
                    (width - inset * 2.0).max(0.5),
                    y_bottom - y_top,
                ],
                color.alpha(alpha),
            );
        }
    }
    shape
}

fn paint_meter(mut shape: Shape, g: Geometry, meter: Meter, master: bool, t: Tokens) -> Shape {
    let top = g.fader_top;
    let height = g.travel();
    let bottom = top + height;
    let pair_w = g.meter_pair_w();
    let x0 = g.meter_x;
    shape = shape.rounded_rect(
        [x0 - 2.0, top - 7.0, pair_w + 4.0, height + 9.0],
        3.0,
        if WORKSPACE {
            t.stroke
        } else {
            t.stroke.alpha(0.48)
        },
    );
    shape = shape.rect(
        [x0 - 1.0, top - 6.0, pair_w + 2.0, height + 7.0],
        t.background,
    );
    // The meter wells stay neutral even on a coloured track. Only measured
    // signal, peak holds and clip lamps can light the two lanes.
    let well = if WORKSPACE {
        t.raised
            .mix(t.stroke, if meter.available() { 0.48 } else { 0.26 })
    } else {
        t.raised.alpha(0.72)
    };
    for side in 0..2 {
        let x = x0 + side as f32 * (g.meter_w + g.meter_gap);
        shape = shape.rect([x, top, g.meter_w, height], well);
    }
    if !meter.available() {
        return shape;
    }
    for db in [6.0, 0.0, -6.0, -12.0, -24.0, -36.0, -48.0, -60.0] {
        if WORKSPACE && height < 48.0 && db != 0.0 {
            continue;
        }
        let y = meter_y(db, top, height);
        shape = shape.line(
            [x0 - 1.0, y],
            [x0 + pair_w + 1.0, y],
            if db == 0.0 { 1.2 } else { 0.7 },
            LineCap::Butt,
            if db == 0.0 {
                t.warning.alpha(0.7)
            } else {
                t.stroke.alpha(0.58)
            },
        );
    }
    let hold_db = meter.hold_db();
    for side in 0..2 {
        let x = x0 + side as f32 * (g.meter_w + g.meter_gap);
        shape = paint_meter_level(
            shape,
            g,
            side,
            meter.peak_db[side],
            if WORKSPACE { 0.50 } else { 0.27 },
            0.0,
            t,
        );
        shape = paint_meter_level(
            shape,
            g,
            side,
            meter.rms_db[side],
            if WORKSPACE { 0.94 } else { 0.88 },
            1.0,
            t,
        );
        if WORKSPACE && meter.peak_db[side] > -60.0 {
            let peak = meter.peak_db[side];
            let y = meter_y(peak, top, height);
            let color = if peak > 0.0 {
                t.danger
            } else if peak >= -12.0 {
                t.warning
            } else {
                t.accent
            };
            shape = shape.rect([x, y, g.meter_w, 1.5], color);
        }
        if hold_db[side] > -60.0 {
            let y = meter_y(hold_db[side], top, height);
            shape = shape.rect(
                [x - 0.5, y - 0.7, g.meter_w + 1.0, 1.4],
                if hold_db[side] > 0. { t.danger } else { t.text },
            );
        }
        // Each side has its own lamp. The existing peak control still
        // acknowledges the stereo latch in one action.
        let lamp = if hold_db[side] > 0. {
            t.danger
        } else {
            t.stroke
        };
        shape = shape.rounded_rect([x, top - 6., g.meter_w, 4.], 1., lamp);
    }
    if !WORKSPACE && (master || g.width >= 120.0) {
        for side in 0..2 {
            let x = x0 + side as f32 * (g.meter_w + g.meter_gap);
            shape = shape.rounded_rect(
                [x - 1.0, bottom - 14.0, g.meter_w + 2.0, 11.0],
                2.0,
                t.background.alpha(0.86),
            );
        }
    }
    shape
}

fn paint_strip(
    height: f32,
    g: Geometry,
    color: Color,
    selected: bool,
    pan: Option<f32>,
    master: bool,
    t: Tokens,
) -> Shape {
    let width = g.width;
    let base = if master {
        t.panel.mix(t.raised, 0.34)
    } else {
        t.panel.mix(t.background, 0.16)
    };
    let mut shape = Shape::with_capacity(96).rect([0.0, 0.0, width, height], base);
    if WORKSPACE {
        let header = if master { t.accent } else { color };
        let opacity = if selected { 0.19 } else { 0.055 };
        shape = shape.rect([0.0, 0.0, width, HEADER_H], header.alpha(opacity));
        shape = shape.rect([0., HEADER_H - 1., width, 1.], header.alpha(0.36));
        let controls_end = g.sections.button_y + BUTTON_H + 4.;
        shape = shape.rect(
            [1., HEADER_H, width - 2., controls_end - HEADER_H],
            t.raised.alpha(0.60),
        );
        let footer = height - g.sections.bottom_h + 2.;
        shape = shape.rect(
            [1., footer, width - 2., height - footer],
            t.raised.alpha(0.56),
        );
        if master {
            shape = shape.rect([0.0, 0.0, 1.0, height], t.accent.alpha(0.55));
        }
    }
    if selected {
        shape = shape.rect(
            [0.0, 0.0, width, height],
            t.accent.alpha(if WORKSPACE { 0.027 } else { 0.045 }),
        );
    }
    // The band identifies the lane; the accent rail and pointer identify selection.
    shape = if master {
        shape.rect([0., 0., width, 3.], color.alpha(0.82))
    } else {
        shape.rect([0., 0., width - 1., 4.], color)
    };
    shape = shape.rect([width - 1.0, 0.0, 1.0, height], t.stroke.alpha(0.58));
    shape = shape.rect([0.0, HEADER_H, width, 1.0], t.stroke.alpha(0.36));
    shape = shape.rect(
        [0.0, g.sections.button_y + BUTTON_H + 5.0, width, 1.0],
        t.stroke.alpha(0.24),
    );
    shape = shape.rect(
        [0.0, height - g.sections.bottom_h + 2.0, width, 1.0],
        t.stroke.alpha(0.28),
    );
    if selected {
        shape = shape.rect([0., 4., 2., height - 4.], t.accent);
        shape = shape.fill([[4., 32.], [4., 42.], [10., 37.]], t.accent);
    }
    if let Some(pan) = pan.filter(|_| g.sections.pan_visible) {
        shape = paint_pan(shape, pan, width, t);
    }
    shape
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChannelKind {
    Track,
    Instrument,
    Group,
    Echo,
    Room,
    Return,
    Master,
}

impl ChannelKind {
    fn tag(self) -> &'static str {
        match self {
            Self::Track => "TRK",
            Self::Instrument => "INST",
            Self::Group => "GROUP",
            Self::Echo => "ECHO",
            Self::Room => "ROOM",
            Self::Return => "RET",
            Self::Master => "MASTER",
        }
    }
}

/// Arrange channels like the NL1 detached mixer: group parents precede their
/// children, folded subtrees are hidden by identity, and echo/room/return
/// buses move to the pinned right bank. The second traversal pass keeps a
/// quarantined parent cycle from hiding strips or recursing on project depth.
fn arrange_mixer_channels(
    tracks: &[Arc<Track>],
    folded: &HashSet<TrackId>,
) -> (Vec<usize>, Vec<usize>) {
    let mut ordered = Vec::new();
    let returns = visit_channels(tracks, folded, |index, _, hidden| {
        if !hidden {
            ordered.push(index);
        }
    });
    (ordered, returns)
}

/// One traversal for both projections. Hidden descendants belong to the
/// outermost folded ancestor, including when their own parent is folded.
fn visit_channels(
    tracks: &[Arc<Track>],
    folded: &HashSet<TrackId>,
    mut visit: impl FnMut(usize, Option<TrackId>, bool),
) -> Vec<usize> {
    let patches: Vec<_> = tracks.iter().map(|t| v2::Patch::read(t).ok()).collect();
    let groups: HashSet<_> = tracks
        .iter()
        .zip(&patches)
        .filter(|(_, patch)| matches!(patch, Some(p) if p.role == v2::Role::Group))
        .map(|(track, _)| track.id())
        .collect();
    let mut children: HashMap<TrackId, Vec<usize>> = HashMap::new();
    let mut roots = Vec::new();
    let mut returns = Vec::new();
    let mut seen = vec![false; tracks.len()];
    for (index, patch) in patches.iter().enumerate() {
        let role = patch.as_ref().map_or(v2::Role::Track, |p| p.role);
        if matches!(role, v2::Role::Echo | v2::Role::Room | v2::Role::Return) {
            returns.push(index);
            seen[index] = true;
        } else if let Some(parent) = patch
            .as_ref()
            .and_then(|p| p.output)
            .filter(|id| groups.contains(id))
        {
            children.entry(parent).or_default().push(index);
        } else {
            roots.push(index);
        }
    }

    let mut stack = Vec::new();
    for root in roots.into_iter().chain(0..tracks.len()) {
        stack.push((root, None, false));
        while let Some((index, parent, hidden)) = stack.pop() {
            if std::mem::replace(&mut seen[index], true) {
                continue;
            }
            let track = &tracks[index];
            visit(index, parent, hidden);
            if let Some(items) = children.get(&track.id()) {
                let owner = if hidden { parent } else { Some(track.id()) };
                let hide = hidden || folded.contains(&track.id());
                stack.extend(items.iter().rev().map(|&child| (child, owner, hide)));
            }
        }
    }
    returns
}

fn channel_kind(s: &Studio, track: &Track) -> ChannelKind {
    match v2::Patch::read(track)
        .map(|patch| patch.role)
        .unwrap_or(v2::Role::Track)
    {
        v2::Role::Group => ChannelKind::Group,
        v2::Role::Echo => ChannelKind::Echo,
        v2::Role::Room => ChannelKind::Room,
        v2::Role::Return => ChannelKind::Return,
        v2::Role::Track => {
            let embedded = track.clips().iter().any(|clip| {
                clip.passthrough().as_json().is_some_and(|raw| {
                    raw.contains("\"org.rizzdaw.pattern\"") || raw.contains("\"org.rizzdaw.rack\"")
                })
            });
            if embedded || s.song.ctl.has_external_instrument(track) {
                ChannelKind::Instrument
            } else {
                ChannelKind::Track
            }
        }
    }
}

fn switch_button(
    track: TrackId,
    name: &str,
    label: &'static str,
    active: bool,
    rect: [f32; 4],
    t: Tokens,
) -> El {
    let key_label = label.to_ascii_lowercase();
    let text_color = if active { t.background } else { t.text };
    let on = if label == "Mute" { t.danger } else { t.warning };
    let face = el()
        .key(format!("mix-{key_label}-{track}"))
        .role("button")
        .label(format!("{label} {name}"))
        .checked(active)
        .size(rect[2], rect[3])
        .center()
        .radius(4.0)
        .fill(if active { on } else { t.raised })
        .border(HAIRLINE, if active { on } else { t.stroke })
        .hover_fill(if active {
            on.mix(t.text, 0.16)
        } else {
            t.stroke
        })
        .focus_ring(2.0, 1.0, t.text)
        .help(format!(
            "{label} {name}. Currently {}. Press to toggle.",
            if active { "on" } else { "off" }
        ))
        .child(text(label).font(STRIP_LABEL).color(text_color));
    let face = if active {
        face.child(
            el().absolute(8., rect[3] - 4.)
                .size(rect[2] - 16., 2.)
                .fill(t.background)
                .a11y_hidden(),
        )
    } else {
        face
    };
    t.interactive_roving(face).on_press(move |s: &mut Studio| {
        s.run(|c| {
            if label == "Mute" {
                c.set_mute(track, !active)
            } else {
                c.set_solo(track, !active)
            }
        })
    })
}

fn entry_field(
    s: &Studio,
    target: Target,
    width: f32,
    height: f32,
    label: String,
    t: Tokens,
) -> Option<El> {
    let entry = s
        .mix
        .entry
        .as_ref()
        .filter(|entry| entry.target == target)?;
    let key = entry_key(target);
    let error = entry.error.is_some();
    let field = rune::text_input(&entry.edit, NUMBER)
        .key(key)
        .label(label)
        .single_line()
        .size(width, height)
        .padding(4.0)
        .color(t.text)
        .fill(t.background)
        .radius(3.0)
        .border(1.0, if error { t.danger } else { t.accent })
        .focus_ring(2.0, 1.0, if error { t.danger } else { t.text })
        .help(if matches!(target, Target::Pan(_)) {
            "Pan: -1 (left) to +1 (right), 0 or C for centre. 25L and 25R also work. Enter applies; Escape cancels."
        } else if error {
            "Invalid or out-of-range value. Correct it, or press Escape to cancel."
        } else {
            "Type a value and press Enter. Examples: -6.5 dB, C, 25L, 25R, -inf."
        })
        // Shared-window close can retire the draft before Rune finishes focus sync.
        .on_edit_opt(move |s: &mut Studio| {
            s.mix
                .entry
                .as_mut()
                .filter(|entry| entry.target == target)
                .map(|entry| &mut entry.edit)
        })
        .on_submit(move |s: &mut Studio, tx: &mut Tx| submit_entry(s, target, tx))
        .on_focus_change(move |s: &mut Studio, focused, _| {
            if !s
                .mix
                .entry
                .as_ref()
                .is_some_and(|entry| entry.target == target)
            {
                return;
            }
            if let Some(entry) = s.mix.entry.as_mut() {
                if focused {
                    entry.blur_pending = false;
                    entry.menu_suspended = false;
                } else {
                    // Presses are offered to the newly hit element before the
                    // menu command has opened it. Defer the blur decision to
                    // the next mixer poll, when menu state is authoritative.
                    entry.blur_pending = true;
                }
            }
        })
        .on_key_preview(move |s: &mut Studio, event, tx: &mut Tx| {
            if event.key == Key::Escape {
                if s.mix
                    .entry
                    .as_ref()
                    .is_some_and(|entry| entry.target == target)
                {
                    cancel_precision_entry(s, tx);
                }
                true
            } else {
                false
            }
        });
    Some(field)
}

struct ValueControlSpec {
    rect: [f32; 4],
    label: String,
    row: MixerControlRow,
    item: MixerControlItem,
    /// Transient exact-entry placement when it should span more than the
    /// readout it replaces — on a narrow strip the pan readout leaves room for
    /// the pan rail, but while the entry holds focus the rail is inert and the
    /// draft deserves the full row.
    entry_rect: Option<[f32; 4]>,
}

fn value_control(
    s: &Studio,
    target: Target,
    control: &Control,
    spec: ValueControlSpec,
    roving: &StripRoving,
    t: Tokens,
) -> El {
    let ValueControlSpec {
        rect,
        label,
        row,
        item,
        entry_rect,
    } = spec;
    // The widened placement only applies while the transient entry actually
    // replaces the readout; `entry_field` is empty otherwise.
    let place = entry_rect.unwrap_or(rect);
    if let Some(field) = entry_field(s, target, place[2], place[3], label.clone(), t) {
        return field.absolute(place[0], place[1]);
    }
    let readout = control.readout();
    let pan = matches!(target, Target::Pan(_));
    let offline = pan && pan_unavailable(s);
    let editing = control.active();
    let font = console::value_font(pan, rect[2], &readout);
    let label = format!("Edit {label}: {readout}");
    let value = text(readout)
        .font(font)
        .color(if editing || (pan && control.value() != 0.) {
            t.accent
        } else {
            t.text
        });
    let value = if !pan && rect[2] >= 112. {
        rune::row()
            .center()
            .gap(8.)
            .child(
                text("Vol")
                    .font(STRIP_META)
                    .color(t.secondary)
                    .a11y_hidden(),
            )
            .child(value)
    } else {
        value
    };
    let face = el()
        .key(format!("mix-readout-{}", target.key()))
        .role("button")
        .label(label)
        .size(rect[2], rect[3])
        .center()
        .radius(4.0)
        .fill(t.background)
        .border(HAIRLINE, if editing { t.accent } else { t.stroke })
        .hover_border(t.accent)
        .focus_ring(2.0, 1.0, t.text)
        .help(if offline {
            PAN_OFFLINE
        } else if pan {
            PAN_TYPE
        } else {
            "Type an exact value. Enter accepts it; Escape cancels."
        })
        .child(value);
    let face = if offline {
        face.disabled(true).opacity(0.55)
    } else {
        t.interactive_roving(face)
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                dispatch_input(s, target, Input::Enter, tx)
            })
    };
    roving_item(s, face, row, item, roving, t).absolute(rect[0], rect[1])
}

fn open_routing_popup(s: &mut Studio, popup: RoutingPopup, tx: &mut Tx) {
    #[cfg(feature = "workspace-experimental")]
    s.mix.navigator.dismiss();
    s.mix.popup = Some(popup);
    tx.focus("mix-routing-popup", false);
    tx.instant();
}

fn close_routing_popup(s: &mut Studio, tx: &mut Tx, restore_focus: bool) {
    if let Some(RoutingPopup::Send { track, index }) = s.mix.popup.take()
        && restore_focus
        && !s.mix.sends.from_return
        && let Some(strip) = routing_strip(s, track)
    {
        // The add button can turn into an expander and removal shifts the
        // following slots. Reveal a mounted target, not a vanished row.
        let visible = strip.visible(s.mix.expanded_sends.contains(&track));
        s.mix.cursor = Some(MixerStrip::Track(track));
        s.mix.control_column = 0;
        s.mix.control_row = if index < visible {
            tx.scroll_into_view(send_target_key(track, index));
            MixerControlRow::Send(index)
        } else {
            MixerControlRow::SendControl
        };
    }
    s.mix.sends.picker = None;
    s.mix.sends.from_return = false;
    #[cfg(feature = "workspace-experimental")]
    s.mix.chooser.dismiss();
    if restore_focus {
        tx.focus("mix-bank", WORKSPACE && tx.focus_visible());
    }
    tx.instant();
}

fn route_text_button(
    key: String,
    label: String,
    visible: impl Into<String>,
    checked: bool,
    size: [f32; 2],
    help: String,
    t: Tokens,
) -> El {
    let visible = visible.into();
    let font = if size[0] >= 70. && visible.chars().count() <= 13 {
        if size[1] >= 24. && size[0] >= 90. {
            STRIP_LABEL
        } else {
            CAPTION
        }
    } else if size[0] >= 32. && visible.chars().count() <= 6 {
        STRIP_META
    } else {
        MICRO
    };
    let caption = text(visible)
        .font(font)
        .color(if checked { t.accent } else { t.text });
    route_button(key, label, caption, checked, size, help, t)
}

// Header and dialog actions have room for full-sized captions even when the
// strip itself is narrow. Keep the dense inline controls on their own scale.
fn route_action(
    key: String,
    label: String,
    visible: &str,
    size: [f32; 2],
    help: String,
    t: Tokens,
) -> El {
    let caption = text(visible.to_owned())
        .font(if WORKSPACE { STRIP_LABEL } else { MICRO })
        .color(t.text);
    route_button(key, label, caption, false, size, help, t)
}

fn route_button(
    key: String,
    label: String,
    caption: El,
    checked: bool,
    size: [f32; 2],
    help: String,
    t: Tokens,
) -> El {
    let face = el()
        .key(key)
        .role("button")
        .label(label)
        .checked(checked)
        .size(size[0], size[1])
        .center()
        .radius(3.0)
        .fill(if checked {
            t.accent.alpha(0.18)
        } else {
            t.raised
        })
        .border(HAIRLINE, t.stroke.alpha(0.58))
        .hover_fill(t.accent.alpha(0.12))
        .focus_ring(2.0, 1.0, t.text)
        .help(help)
        .child(caption);
    t.interactive(face).press_on_return()
}

fn send_add_button(strip: &RoutingStrip, index: usize, width: f32, height: f32, t: Tokens) -> El {
    let track = strip.track;
    let revision = strip.revision;
    let needs_return = sends::needs_return(strip);
    route_text_button(
        send_target_key(track, index),
        if needs_return {
            "Add a post-fader send · choose a new return first".into()
        } else {
            format!("Add send {} to an existing bus · Post-fader by default", index + 1)
        },
        if width >= 90.0 { "+ Send · Post" } else { "+ Send" },
        false,
        [width, height],
        if needs_return {
            "Choose a new return, then confirm the send separately.".into()
        } else {
            "Choose Post-fader or Pre-fader, then a return, room, echo or group. Use + Return to create a bus.".into()
        },
        t,
    )
    .on_press(move |s: &mut Studio, tx: &mut Tx| {
        if let Some(strip) = routing_strip(s, track).filter(|strip| strip.revision == revision) {
            sends::open(s, &strip, index, tx);
        }
    })
}

fn send_expander_button(
    track: TrackId,
    expanded: bool,
    hidden: usize,
    width: f32,
    height: f32,
    t: Tokens,
) -> El {
    let visible = if expanded {
        "Less".to_owned()
    } else {
        format!("+{hidden}")
    };
    route_text_button(
        format!("mix-send-expander-{track}"),
        if expanded {
            "Show fewer sends".into()
        } else {
            format!("Show {hidden} more sends")
        },
        visible,
        expanded,
        [width, height],
        if expanded {
            "Collapse the send list to two rows.".into()
        } else {
            "Expand the send list to show up to eight rows.".into()
        },
        t,
    )
    .on_press(move |s: &mut Studio, tx: &mut Tx| {
        if expanded {
            s.mix.expanded_sends.remove(&track);
        } else {
            s.mix.expanded_sends.insert(track);
        }
        tx.instant();
    })
}

fn send_level_control(
    s: &Studio,
    strip: &RoutingStrip,
    index: usize,
    width: f32,
    height: f32,
    roving: &StripRoving,
    t: Tokens,
) -> El {
    let track = strip.track;
    let revision = strip.revision;
    let target = RoutingTarget::SendLevel { track, index };
    let Some(slot) = strip.sends.get(index).copied() else {
        return el().size(width, height);
    };
    let destination = track_label(&strip.destinations, slot.target).unwrap_or("Missing");
    let label = format!("Send {} level to {destination}", index + 1);
    #[cfg(not(feature = "workspace-experimental"))]
    if let Some(field) = routing_entry_field(s, target, width, height, label.clone(), t) {
        return field;
    }
    let control = display_routing_control(s, target, slot.db);
    let fraction = control.position();
    let face = el()
        .size(width, height)
        .center()
        .radius(3.0)
        .fill(t.background.alpha(0.42))
        .border(HAIRLINE, t.stroke.alpha(0.58))
        .hover_border(t.text)
        .focus_ring(2.0, 1.0, t.text)
        .help(format!(
            "{label}. Left selects the destination. Page Up/Down or focused wheel adjusts gain. Drag vertically; hold Shift for fine adjustment. Enter types an exact value. Double-click resets to -12 dB. The edit commits on release."
        ))
        .child(
            text(compact_db(control.value()))
                .font(if width >= 38. { NUMBER } else { SMALL_NUMBER })
                .color(t.text),
        )
        .child(
            el().absolute(2.0, height - 2.5)
                .size(((width - 4.0) * fraction).max(1.0), 1.2)
                .fill(t.accent.alpha(0.72))
                .a11y_hidden(),
        );
    roving_item(
        s,
        rizzdaw_rune::bind_rune_composite_control!(
            face,
            &control,
            target.control_key(),
            label,
            Studio,
            move |s: &mut Studio, input: Input, tx: &mut Tx| {
                if s.song.ctl.document_revision() != revision {
                    s.mix.sends.gestures.remove(&target);
                    s.mix.routing_controls.borrow_mut().remove(&target);
                    return;
                }
                dispatch_routing_input(s, target, mixer_binding_input(input), tx)
            },
            "mix-bank"
        ),
        MixerControlRow::Send(index),
        MixerControlItem::SendLevel { target },
        roving,
        t,
    )
}

fn send_row(
    s: &Studio,
    strip: &RoutingStrip,
    index: usize,
    width: f32,
    layout: RoutingLayout,
    roving: &StripRoving,
    t: Tokens,
) -> El {
    let track = strip.track;
    let Some(slot) = strip.sends.get(index).copied() else {
        return el().size(width, layout.row_h);
    };
    let destination = track_label(&strip.destinations, slot.target);
    let missing = destination.is_none();
    let destination = destination.unwrap_or("Missing");
    let level_width = if width < 106. {
        32.
    } else if width < 131. {
        38.
    } else {
        44.
    };
    let target_width = (width - level_width - layout.gap).max(24.0);
    let revision = strip.revision;
    let tap = if slot.pre { "Pre-fader" } else { "Post-fader" };
    let name = if slot.pre {
        format!("Pre · {destination}")
    } else {
        format!("{destination} · Post")
    };
    let face = el()
        .key(send_target_key(track, index))
        .role("button")
        .label(format!(
            "Edit send {} from this channel to {destination} · {tap}",
            index + 1
        ))
        .size(target_width, layout.row_h)
        .radius(3.0)
        .fill(if missing {
            t.warning.alpha(0.12)
        } else {
            t.background.alpha(0.3)
        })
        .border(
            HAIRLINE,
            if missing {
                t.warning.alpha(0.75)
            } else {
                t.stroke.alpha(0.58)
            },
        )
        .hover_fill(t.text.alpha(0.05))
        .focus_ring(2.0, 1.0, t.text)
        .help(format!(
            "Send {} to {destination} · {tap}. Right selects gain. Click or press Enter for destination, pre/post and disconnect options.",
            index + 1
        ))
        .child(
            text(name)
                .font(CAPTION)
                .w((target_width - 7.0).max(12.0))
                .truncate_fade()
                .color(if missing { t.warning } else { t.text })
                .absolute(4.0, (layout.row_h - 16.) * 0.5),
        );
    el().key(format!("wui-send-{track}-row-{}", slot.target))
        .role("group")
        .label(format!(
            "Send to {destination} · {tap} · {:+.2} dB",
            slot.db
        ))
        .size(width, layout.row_h)
        .child(
            roving_item(
                s,
                t.interactive_roving(face)
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if let Some(strip) = routing_strip(s, track).filter(|strip| {
                            strip.revision == revision && strip.sends.get(index) == Some(&slot)
                        }) {
                            sends::open(s, &strip, index, tx);
                        }
                    }),
                MixerControlRow::Send(index),
                MixerControlItem::SendTarget { track, index },
                roving,
                t,
            )
            .absolute(0.0, 0.0),
        )
        .child(
            send_level_control(s, strip, index, level_width, layout.row_h, roving, t)
                .absolute(target_width + layout.gap, 0.0),
        )
}

fn send_control_row(
    s: &Studio,
    strip: &RoutingStrip,
    expanded: bool,
    width: f32,
    layout: RoutingLayout,
    roving: &StripRoving,
    t: Tokens,
) -> El {
    let len = strip.sends.len();
    let hidden = len.saturating_sub(2);
    let can_add = len < 8;
    let add_index = len;
    let half = ((width - layout.gap) / 2.0).max(24.0);
    if !expanded && len > 2 {
        return roving_item(
            s,
            send_expander_button(strip.track, false, hidden, width, layout.row_h, t),
            MixerControlRow::SendControl,
            MixerControlItem::SendExpander { track: strip.track },
            roving,
            t,
        );
    }
    if expanded && len > 2 {
        if can_add {
            return el()
                .size(width, layout.row_h)
                .child(
                    roving_item(
                        s,
                        send_add_button(strip, add_index, half, layout.row_h, t),
                        MixerControlRow::SendControl,
                        MixerControlItem::SendAdd {
                            track: strip.track,
                            index: add_index,
                        },
                        roving,
                        t,
                    )
                    .absolute(0.0, 0.0),
                )
                .child(
                    roving_item(
                        s,
                        send_expander_button(strip.track, true, hidden, half, layout.row_h, t),
                        MixerControlRow::SendControl,
                        MixerControlItem::SendExpander { track: strip.track },
                        roving,
                        t,
                    )
                    .absolute(width - half, 0.0),
                );
        }
        return roving_item(
            s,
            send_expander_button(strip.track, true, hidden, width, layout.row_h, t),
            MixerControlRow::SendControl,
            MixerControlItem::SendExpander { track: strip.track },
            roving,
            t,
        );
    }
    if can_add {
        return roving_item(
            s,
            send_add_button(strip, add_index, width, layout.row_h, t),
            MixerControlRow::SendControl,
            MixerControlItem::SendAdd {
                track: strip.track,
                index: add_index,
            },
            roving,
            t,
        );
    }
    // Invalid imported projects are quarantined by graph validation, but keep
    // a legible inert row if one somehow reaches the projection.
    el().size(width, layout.row_h).child(
        text("8 sends")
            .font(MICRO)
            .color(t.secondary)
            .absolute(4.0, 3.0),
    )
}

fn duck_row(
    s: &Studio,
    strip: &RoutingStrip,
    width: f32,
    height: f32,
    roving: &StripRoving,
    t: Tokens,
) -> El {
    let track = strip.track;
    let duck = strip.duck;
    let source = match duck.source {
        None => "Off",
        Some(id) => track_label(&strip.sources, id).unwrap_or("Missing"),
    };
    let active = duck.source.is_some();
    // At 104 pt strip pitch the detector has just 90 pt. Only an active
    // source needs a dB column; never fade the short, fixed Off state.
    let value_width = if active { 31.0 } else { 14.0 };
    let source_text = text(source).font(CAPTION).color(t.text);
    let source_text = if active {
        source_text
            .w((width - 42.0 - value_width).max(14.0))
            .truncate_fade()
    } else {
        source_text
    };
    let face = el()
        .key(duck_row_key(track))
        .role("button")
        .label(format!("Edit duck detector: source {source}"))
        .checked(active)
        .size(width, height)
        .radius(3.0)
        .fill(if active {
            t.accent.alpha(0.12)
        } else {
            t.background.alpha(0.24)
        })
        .border(HAIRLINE, t.stroke.alpha(0.58))
        .hover_fill(t.text.alpha(0.05))
        .focus_ring(2.0, 1.0, t.text)
        .help("Open ducking controls for source, amount, attack, release and muted-trigger tap.")
        .child(
            text("Duck")
                .font(if WORKSPACE { CAPTION } else { STRIP_META })
                .color(if active { t.accent } else { t.secondary })
                .absolute(4.0, (height - if WORKSPACE { 16. } else { 14. }) * 0.5),
        )
        .child(source_text.absolute(38.0, (height - 16.) * 0.5))
        .child(
            text(if active {
                compact_db(duck.amount_db)
            } else {
                "+".into()
            })
            .font(SMALL_NUMBER)
            .color(if active { t.text } else { t.secondary })
            .absolute(width - value_width, (height - 14.) * 0.5),
        );
    roving_item(
        s,
        t.interactive_roving(face)
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                open_routing_popup(s, RoutingPopup::Duck { track }, tx);
            }),
        MixerControlRow::Duck,
        MixerControlItem::Duck { track },
        roving,
        t,
    )
}

fn routing_section(
    s: &Studio,
    strip: &RoutingStrip,
    expanded: bool,
    layout: RoutingLayout,
    strip_width: f32,
    roving: &StripRoving,
    t: Tokens,
) -> El {
    let width = (strip_width - 14.0).max(44.0);
    let mut content = el()
        .key(format!("mix-routes-content-{}", strip.track))
        .size(width, layout.content_height);
    let mut y = 2.0;
    for index in 0..layout.visible {
        content =
            content.child(send_row(s, strip, index, width, layout, roving, t).absolute(0.0, y));
        y += layout.row_h + layout.gap;
    }
    let control_y = (layout.viewport_height - layout.row_h * 2.0 - layout.gap).max(0.0);
    let scroll_h = (control_y - layout.gap - layout.output_h).max(0.0);
    // Shrinking the viewport can clip a selected send without any key event.
    // Re-key only the separator so a resize never remounts gesture controls.
    let track = strip.track;
    let mut divider = el()
        .key(format!("mix-send-divider-{track}-{scroll_h}"))
        .absolute(0.0, control_y - 1.0)
        .size(width, 1.0)
        .fill(t.stroke.alpha(0.32))
        .a11y_hidden();
    if roving.active_strip == MixerStrip::Track(track)
        && let MixerControlRow::Send(index) = s.mix.control_row
        && index < layout.visible
    {
        divider = divider.on_mount(move |_: &mut Studio, tx| {
            tx.scroll_into_view_in(
                format!("mix-send-scroll-{track}"),
                send_target_key(track, index),
            );
        });
    }
    let mut section = el()
        .key(format!("mix-routes-{}", strip.track))
        .role("group")
        .label("Sends and ducking")
        .size(width, layout.viewport_height);
    if layout.visible > 0 {
        section = section.child(
            el().key(format!("mix-send-scroll-{}", strip.track))
                .size(width, scroll_h)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(5.0)
                .child(
                    el().key(format!("wui-send-{}", strip.track))
                        .size(width, layout.content_height)
                        .child(content),
                )
                .absolute(0.0, layout.output_h),
        );
    }
    if layout.output_h > 0. || (WORKSPACE && layout.visible == 0 && scroll_h >= layout.row_h) {
        let output = match strip.output {
            Some(id) => track_label(&strip.sources, id).unwrap_or("Unknown"),
            None => "Master",
        };
        let label = format!("Out → {output}");
        section = section.child(
            text(label.clone())
                .key(format!("mix-output-{track}"))
                .font(CAPTION)
                .color(t.secondary)
                .w(width - 8.0)
                .truncate_fade()
                .help_when_truncated(label)
                .absolute(4.0, (layout.row_h - 16.) * 0.5),
        );
    }
    section
        .child(divider)
        .child(
            send_control_row(s, strip, expanded, width, layout, roving, t).absolute(0.0, control_y),
        )
        .child(
            duck_row(s, strip, width, layout.row_h, roving, t)
                .absolute(0.0, layout.viewport_height - layout.row_h),
        )
}

fn popup_frame(width: f32, height: f32, label: String, t: Tokens) -> El {
    el().key("mix-routing-popup")
        .role("dialog")
        .label(label)
        // Rune previews keys outermost first. Bound that walk here while the
        // popup owns focus so Studio's Escape-to-Arrange preview cannot run
        // before the send search or this dialog. Leave outside keys alone.
        // A held Enter that created a return cannot also confirm its send.
        .key_layer(|_: &mut Studio, event, tx| event.key == Key::Enter && tx.key_repeat())
        .focusable(true)
        .focus_ring(2.0, 1.0, t.text)
        .on_press(|_: &mut Studio, _: &mut Tx| {})
        .on_escape(|s: &mut Studio, tx| {
            #[cfg(feature = "workspace-experimental")]
            if matches!(s.mix.popup, Some(RoutingPopup::Send { .. })) && chooser::escape(s, tx) {
                return;
            }
            close_routing_popup(s, tx, true);
        })
        .size(width, height)
        .fill(t.panel)
        .radius(7.0)
        .border(1.0, t.stroke)
        .clip_rounded(7.0)
        .shadow(8.0, 24.0, t.background.alpha(0.5))
}

fn popup_row_scroll(
    key: String,
    width: f32,
    viewport_height: f32,
    content_height: f32,
    content: El,
) -> El {
    el().key(key)
        .size(width, viewport_height)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(4.0)
        .child(content.size(width, content_height))
}

/// Navigate the rows actually offered by a picker. Moving focus never
/// invokes an action; Enter still goes through the row's validated press.
#[cfg(feature = "workspace-experimental")]
fn picker_keys(rows: El, scroll: &'static str, keys: Vec<String>) -> El {
    rows.on_key_preview(move |_: &mut Studio, event, tx| {
        if !event.mods.is_empty() {
            return false;
        }
        let Some(index) = keys
            .iter()
            .position(|key| tx.focused() == Some(key.as_str()))
        else {
            // Incoming feeds have their own paged navigation.
            return false;
        };
        let next = match event.key {
            Key::Up => index.saturating_sub(1),
            Key::Down => (index + 1).min(keys.len() - 1),
            Key::Home => 0,
            Key::End => keys.len() - 1,
            _ => return false,
        };
        tx.focus(keys[next].clone(), true);
        tx.scroll_into_view_in(scroll, keys[next].clone());
        true
    })
}

fn send_popup(s: &Studio, strip: &RoutingStrip, index: usize, w: f32, h: f32, t: Tokens) -> El {
    let track = strip.track;
    let address = sends::Address::new(strip, index);
    let old = strip.sends.get(index).copied();
    let selected_pre = old.map_or(s.mix.sends.draft_pre, |slot| slot.pre);
    let width = (w - 12.).clamp(216., if WORKSPACE { 308. } else { 272. });
    let inner = width - 20.0;
    let disconnect_h = if old.is_some() { 32.0 } else { 0.0 };
    let list_y = if old.is_some() { 111.0 } else { 80.0 };
    let available = h - 12. - list_y - disconnect_h - 9.;
    #[cfg(not(feature = "workspace-experimental"))]
    let choices: Vec<_> = strip
        .destinations
        .iter()
        .filter(|(target, _)| strip.permits_send(index, *target))
        .map(|(target, name)| (*target, send_choice_label(s, strip, *target, name)))
        .collect();
    #[cfg(not(feature = "workspace-experimental"))]
    let (row_h, row_step, list_content_h, list_h) = {
        let height = choices.len().max(1) as f32 * 25.0 - 1.0;
        (24., 25., height, height.min(available.clamp(24., 104.)))
    };
    #[cfg(feature = "workspace-experimental")]
    let list_h = chooser::height(available + 16.) - 16.;
    let height = list_y + list_h + disconnect_h + 9.0;
    let own = track_label(&strip.sources, strip.track).unwrap_or("Channel");
    let heading = match old {
        Some(slot) => format!(
            "{own}  →  {}",
            send_choice_label(
                s,
                strip,
                slot.target,
                track_label(&strip.destinations, slot.target).unwrap_or("Missing destination")
            )
        ),
        None => format!(
            "{} · {} dB · {own}",
            if selected_pre { "Pre" } else { "Post" },
            sends::DEFAULT_DB
        ),
    };
    // A narrow split may have no room beside the trigger. A short dock can
    // unmount it altogether. Keep the picker in panel coordinates there.
    let mut popup = popup_frame(
        width,
        height,
        format!("Send {} options · {heading}", index + 1),
        t,
    )
    .child(
        text(heading.clone())
            .key("mix-send-preview")
            .font(LABEL)
            .w(inner)
            .truncate_fade()
            .help_when_truncated(heading)
            .color(t.text)
            .absolute(10.0, 9.0)
            .a11y_hidden(),
    );
    #[cfg(not(feature = "workspace-experimental"))]
    {
        popup = popup.child(
            text("DESTINATION")
                .font(MICRO)
                .color(t.secondary)
                .absolute(10.0, list_y - 16.0)
                .a11y_hidden(),
        );
    }

    let tap_w = (inner - 4.0) / 2.0;
    for (pre, label, x) in [
        (false, "Post-fader", 10.0),
        (true, "Pre-fader", 10.0 + tap_w + 4.0),
    ] {
        popup = popup.child(
            route_text_button(
                format!(
                    "mix-send-tap-{}-{}",
                    if pre { "pre" } else { "post" },
                    track
                ),
                format!("Use {label} tap for send {} · {own}", index + 1),
                label,
                selected_pre == pre,
                [tap_w, 24.0],
                if pre {
                    "Before source fader, mute and pan. Muting the source can leave the return audible.".into()
                } else {
                    "Follows source fader, mute and pan. Muting the source silences its send.".into()
                },
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                sends::picker_edit(s, address, sends::Edit::Tap(pre), tx)
            })
            .absolute(x, 31.0),
        );
    }

    if let Some(slot) = old {
        popup = popup.child(sends::gain_row(strip, address, slot, inner, t).absolute(10., 60.));
    }
    #[cfg(feature = "workspace-experimental")]
    {
        popup = popup.child(
            chooser::view(s, strip, index, inner, list_h + 16., t).absolute(10., list_y - 16.),
        );
    }
    #[cfg(not(feature = "workspace-experimental"))]
    if choices.is_empty() {
        popup = popup.child(
            text("No available buses · add a return")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(10.0, list_y + 3.0),
        );
    } else {
        let mut rows = el().key(format!("mix-send-choices-{track}-{index}"));
        for (row, (target, name)) in choices.iter().enumerate() {
            let y = row as f32 * row_step;
            let target = *target;
            let selected = old.is_some_and(|slot| slot.target == target);
            rows = rows.child(
                route_text_button(
                    format!("mix-send-choice-{track}-{index}-{target}"),
                    format!("Send {} to {name}", index + 1),
                    name.clone(),
                    selected,
                    [inner, row_h],
                    format!("Route send {} to {name}.", index + 1),
                    t,
                )
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    sends::picker_edit(s, address, sends::Edit::Destination(target), tx)
                })
                .absolute(0.0, y),
            );
        }
        popup = popup.child(
            popup_row_scroll(
                format!("mix-send-choice-scroll-{track}-{index}"),
                inner,
                list_h,
                list_content_h,
                rows,
            )
            .absolute(10.0, list_y),
        );
    }

    if old.is_some() {
        popup = popup.child(
            route_text_button(
                format!("mix-send-disconnect-{track}-{index}"),
                format!("Disconnect send {}", index + 1),
                "Remove send",
                false,
                [inner, 25.0],
                "Remove this send. Following sends move up one row.".into(),
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                sends::picker_edit(s, address, sends::Edit::Remove, tx)
            })
            .absolute(10.0, list_y + list_h + 5.0),
        );
    }
    if !s.mix.sends.from_return && w >= 2. * width + 180. && h >= 430. {
        popup
            .anchored(send_target_key(track, index), Side::Left, Align::Start, 3.)
            .anchored_margin(6.)
    } else {
        let x = ((w - width) * 0.5).max(0.);
        if height > h {
            el().absolute(x, 0.)
                .size(width, h.max(1.))
                .scroll(ScrollSpec::default())
                .child(popup.min_h(height))
        } else {
            popup.absolute(x, (h - height) * 0.5)
        }
    }
}

fn routing_slider_control(
    s: &Studio,
    target: RoutingTarget,
    current: f32,
    label: String,
    width: f32,
    height: f32,
    t: Tokens,
) -> El {
    if let Some(field) = routing_entry_field(s, target, width, height, label.clone(), t) {
        return field;
    }
    let control = display_routing_control(s, target, current);
    let rail_w = (width - 12.0).max(8.0);
    let position = control.position().clamp(0.0, 1.0);
    let fill_w = rail_w * position;
    let handle_x = 6.0 + fill_w;
    let face = el()
        .size(width, height)
        .radius(3.0)
        .fill(t.background.alpha(0.3))
        .border(HAIRLINE, t.stroke.alpha(0.58))
        .hover_border(t.text)
        .focus_ring(2.0, 1.0, t.text)
        .help(format!(
            "{label}. Drag horizontally; hold Shift for fine adjustment. Focused arrows or wheel step the value. Enter types an exact value. Double-click resets. The whole duck commits on release."
        ))
        .child(
            text(label.clone())
                .font(MICRO)
                .color(t.secondary)
                .absolute(6.0, 3.0),
        )
        .child(
            text(control.readout())
                .font(MICRO)
                .color(t.text)
                .absolute(width - 63.0, 3.0),
        )
        .child(
            el().absolute(6.0, height - 8.0)
                .size(rail_w, 2.0)
                .fill(t.stroke.alpha(0.7))
                .a11y_hidden(),
        )
        .child(
            el().absolute(6.0, height - 8.0)
                .size(fill_w.max(1.0), 2.0)
                .fill(t.accent)
                .a11y_hidden(),
        )
        .child(
            el().absolute(handle_x - 3.0, height - 12.0)
                .size(6.0, 10.0)
                .radius(2.0)
                .fill(t.text)
                .a11y_hidden(),
        );
    let bound = rizzdaw_rune::bind_rune_control!(
        face,
        &control,
        target.control_key(),
        label,
        Studio,
        move |s: &mut Studio, input: Input, tx: &mut Tx| {
            dispatch_routing_input(s, target, mixer_binding_input(input), tx)
        }
    );
    bound.on_drag(move |s: &mut Studio, d, tx| {
        let action = match d.phase {
            rune::Phase::Down => Input::Down { travel: 160.0 },
            rune::Phase::Up if d.cancelled() => Input::Cancel,
            _ => Input::Drag {
                dy: -d.dx,
                fine: tx.mods().shift,
                released: d.phase == rune::Phase::Up,
            },
        };
        dispatch_routing_input(s, target, action, tx);
    })
}

fn choose_duck_source(s: &mut Studio, track: TrackId, source: Option<TrackId>, tx: &mut Tx) {
    if let Some(strip) = routing_strip(s, track) {
        let mut duck = strip.duck;
        duck.source = source;
        if source.is_some()
            && strip.duck.source.is_none()
            && let Some(pending) = s.mix.duck_trigger_drafts.remove(&track)
        {
            duck.muted_trigger = pending;
        }
        apply_strip_action(s, &strip, Action::Duck(duck));
    }
    tx.instant();
}

fn toggle_duck_muted(s: &mut Studio, track: TrackId, tx: &mut Tx) {
    let Some(strip) = routing_strip(s, track) else {
        return;
    };
    if strip.duck.source.is_none() {
        let current = s
            .mix
            .duck_trigger_drafts
            .get(&track)
            .copied()
            .unwrap_or(strip.duck.muted_trigger);
        s.mix.duck_trigger_drafts.insert(track, !current);
        tx.instant();
    } else {
        let mut duck = strip.duck;
        duck.muted_trigger = !duck.muted_trigger;
        apply_strip_action(s, &strip, Action::Duck(duck));
    }
}

fn duck_popup(s: &Studio, strip: &RoutingStrip, t: Tokens) -> El {
    let track = strip.track;
    let duck = strip.duck;
    let width = 252.0;
    let inner = width - 20.0;
    let row_h = 20.0;
    let row_step = row_h + 1.0;
    let sources: Vec<_> = strip
        .sources
        .iter()
        .filter(|(id, _)| *id != track)
        .map(|(id, name)| (*id, name.clone()))
        .collect();
    let rows = sources.len() + 1;
    let list_content_h = rows as f32 * row_step - 1.0;
    let list_h = list_content_h.min(62.0);
    let list_y = 42.0;
    let toggle_y = list_y + list_h + 5.0;
    let slider_y = toggle_y + 27.0;
    let slider_h = 27.0;
    let height = slider_y + slider_h * 3.0 + 6.0 + 8.0;
    let own = track_label(&strip.sources, track).unwrap_or("Channel");
    let selected_none = duck.source.is_none();
    let muted = if duck.source.is_none() {
        s.mix
            .duck_trigger_drafts
            .get(&track)
            .copied()
            .unwrap_or(duck.muted_trigger)
    } else {
        duck.muted_trigger
    };
    let mut popup = popup_frame(width, height, format!("Duck options for {own}"), t)
        .anchored_fit(duck_row_key(track), Side::Bottom, Align::Start, 3.)
        .anchored_margin(6.)
        .child(
            text(format!("Duck · {own}"))
                .font(MICRO)
                .color(t.secondary)
                .absolute(10.0, 8.0)
                .a11y_hidden(),
        )
        .child(
            // MeterFrame carries bus peaks/RMS only. Neither those nor the
            // configured amount measure the signal at the selected tap.
            text(if selected_none {
                "Source · Detector off"
            } else {
                "Source · Detector level unavailable"
            })
            .key("mix-duck-detector-status")
            .font(MICRO)
            .color(t.secondary)
            .absolute(10.0, 27.0),
        );

    let mut rows_el = el().key(format!("mix-duck-sources-{track}"));
    rows_el = rows_el.child(
        route_text_button(
            format!("mix-duck-source-none-{track}"),
            format!("No duck source for {own}"),
            "None",
            selected_none,
            [inner, row_h],
            "Disable ducking on this channel.".into(),
            t,
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| choose_duck_source(s, track, None, tx))
        .absolute(0.0, 0.0),
    );
    for (row, (source, name)) in sources.iter().enumerate() {
        let source = *source;
        rows_el = rows_el.child(
            route_text_button(
                format!("mix-duck-source-{track}-{source}"),
                format!("Duck {own} from {name}"),
                name.clone(),
                duck.source == Some(source),
                [inner, row_h],
                format!("Use {name} as the ducking trigger."),
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                choose_duck_source(s, track, Some(source), tx)
            })
            .absolute(0.0, (row + 1) as f32 * row_step),
        );
    }
    popup = popup.child(
        popup_row_scroll(
            format!("mix-duck-source-scroll-{track}"),
            inner,
            list_h,
            list_content_h,
            rows_el,
        )
        .absolute(10.0, list_y),
    );

    popup = popup.child(
        route_text_button(
            format!("mix-duck-muted-{track}"),
            format!("Use muted trigger for {own}"),
            "Use muted trigger",
            muted,
            [inner, 20.0],
            "Take the trigger before mute and the channel fader. When no source is selected, this choice is remembered and commits with the new source.".into(),
            t,
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| toggle_duck_muted(s, track, tx))
        .absolute(10.0, toggle_y),
    );

    let controls = [
        (RoutingTarget::DuckAmount(track), duck.amount_db, "Amount"),
        (RoutingTarget::DuckAttack(track), duck.attack_ms, "Attack"),
        (
            RoutingTarget::DuckRelease(track),
            duck.release_ms,
            "Release",
        ),
    ];
    for (row, (target, value, name)) in controls.into_iter().enumerate() {
        popup = popup.child(
            routing_slider_control(s, target, value, name.to_owned(), inner, slider_h, t)
                .absolute(10.0, slider_y + row as f32 * (slider_h + 3.0)),
        );
    }
    popup
}

fn add_return(s: &mut Studio, kind: ReturnKind) -> Option<TrackId> {
    if !routing_allowed(s) {
        return None;
    }
    // Appending a bus leaves every source clip intact. Keep the arrangement's
    // selection and time anchor through Studio::run's structural reindex.
    let selection = std::mem::take(&mut s.edit.group);
    let (anchor, left) = (s.anchor, s.left);
    let mut added = None;
    s.run(|c| {
        added = Some(c.add_return(kind)?);
        Ok(())
    });
    s.edit.group = selection;
    (s.anchor, s.left) = (anchor, left);
    added
}

fn choose_add_return(s: &mut Studio, kind: ReturnKind, tx: &mut Tx) {
    let added = add_return(s, kind);
    if let Some(id) = added {
        s.mix.popup = None;
        s.mix.cursor = Some(MixerStrip::Track(id));
        s.mix.control_row = MixerControlRow::Select;
        s.mix.control_column = 0;
        tx.scroll_into_view(format!("mix-strip-{id}"));
        tx.focus("mix-bank", false);
    }
    tx.instant();
}

fn add_return_popup(t: Tokens) -> El {
    let width = 208.0;
    let inner = width - 20.0;
    let row_h = 21.0;
    let row_step = row_h + 2.0;
    let height = 34.0 + row_step * 4.0 + 7.0;
    let mut popup = popup_frame(width, height, "Add a return or group".into(), t)
        .anchored_fit("mix-add-return", Side::Bottom, Align::Start, 3.)
        .anchored_margin(6.)
        .child(
            text("Create a new return or group")
                .font(MICRO)
                .color(t.secondary)
                .absolute(10.0, 9.0)
                .a11y_hidden(),
        );
    for (row, (kind, label, help)) in [
        (
            ReturnKind::Reverb,
            "Reverb return",
            "Add a dry Return bus with a Reverb insert explicitly set to 100% wet.",
        ),
        (
            ReturnKind::Delay,
            "Delay return",
            "Add a dry Return bus with a Delay insert explicitly set to 100% wet.",
        ),
        (
            ReturnKind::Empty,
            "Empty return",
            "Add a dry Return bus with no insert.",
        ),
        (
            ReturnKind::Group,
            "Group",
            "Add a group bus in the channel bank. Tracks can use it as their output.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!(
            "mix-add-return-{}",
            match kind {
                ReturnKind::Reverb => "reverb",
                ReturnKind::Delay => "delay",
                ReturnKind::Empty => "empty",
                ReturnKind::Group => "group",
            }
        );
        popup = popup.child(
            route_action(
                key,
                format!("Create a new {label} without connecting a send"),
                label,
                [inner, row_h],
                help.into(),
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| choose_add_return(s, kind, tx))
            .absolute(10.0, 30.0 + row as f32 * row_step),
        );
    }
    popup
}

fn routing_overlay(s: &Studio, w: f32, h: f32, t: Tokens, strips: &[RoutingStrip]) -> El {
    let Some(popup) = s.mix.popup else {
        return el();
    };
    let popup_el = match popup {
        #[cfg(feature = "workspace-experimental")]
        RoutingPopup::Insert(binding) => inserts::popup(s, binding, w, h, t),
        #[cfg(feature = "workspace-experimental")]
        RoutingPopup::Routes(owner) => routes::popup(s, owner, w, h, t),
        RoutingPopup::Send { track, index } => {
            let Some(strip) = strips
                .iter()
                .find(|strip| strip.track == track)
                .filter(|strip| {
                    s.mix
                        .sends
                        .picker
                        .as_ref()
                        .is_some_and(|binding| binding.matches(s, strip, index))
                })
            else {
                return el();
            };
            send_popup(s, strip, index, w, h, t)
        }
        RoutingPopup::Duck { track } => {
            let Some(strip) = strips.iter().find(|strip| strip.track == track) else {
                return el();
            };
            duck_popup(s, strip, t)
        }
        RoutingPopup::AddReturn => add_return_popup(t),
    };
    let scrim = el()
        .key("mix-routing-scrim")
        .role("none")
        .absolute(0.0, 0.0)
        .size(w, h)
        .hover_passes_below()
        .press_on_down()
        .on_press(|s: &mut Studio, tx: &mut Tx| close_routing_popup(s, tx, false))
        .on_wheel(|s: &mut Studio, _, tx| {
            close_routing_popup(s, tx, false);
            true
        });
    el().key("mix-routing-layer")
        .absolute(0.0, 0.0)
        .size(w, h)
        .child(scrim)
        .child(popup_el)
}

#[derive(Clone, Copy)]
struct StripSpec {
    width: f32,
    height: f32,
    position: usize,
    active: MixerStrip,
    routing_height: f32,
    #[cfg(feature = "workspace-experimental")]
    pairs: bool,
}

fn strip(
    s: &Studio,
    channel: Option<(usize, &Track)>,
    projection: &bank::Projection,
    spec: StripSpec,
    t: Tokens,
) -> El {
    let StripSpec {
        width,
        height: h,
        position: strip_position,
        active: active_strip,
        routing_height,
        #[cfg(feature = "workspace-experimental")]
        pairs,
    } = spec;
    let id = channel.map(|(_, track)| track.id());
    let key = id.map_or_else(|| "master".to_owned(), |id| id.to_string());
    let name = channel.map_or("Master", |(_, track)| track.name());
    let selected = channel.is_some_and(|(i, _)| s.track == i);
    // Channels and returns carry the document index even when the bank is folded.
    let color = channel.map_or(t.accent, |(index, track)| {
        crate::art::lane_colour(track, index)
    });
    let kind = channel.map_or(ChannelKind::Master, |(_, track)| channel_kind(s, track));
    let master = channel.is_none();
    let routing = id.and_then(|id| projection.route(id));
    let routing_expanded = routing.is_some_and(|strip| s.mix.expanded_sends.contains(&strip.track));
    let routing_layout = routing.map(|strip| {
        let mut layout = routing_layout(strip, routing_expanded, h);
        if WORKSPACE {
            layout.viewport_height = routing_height;
        }
        layout
    });
    let strip_cursor = id.map_or(MixerStrip::Master, MixerStrip::Track);
    let roving_rows = control_rows(master, routing, routing_expanded, routing_layout);
    let roving = StripRoving {
        active_strip,
        strip: strip_cursor,
        rows: &roving_rows,
        strip_position,
        group: kind == ChannelKind::Group,
        route: routing,
        expanded: routing_expanded,
        layout: routing_layout,
    };
    let g = Geometry::routed(
        width,
        h,
        master,
        routing_layout.map_or(routing_height, |layout| layout.viewport_height),
    );
    let (g, footer) = console::footer(g, h);
    let meter = s.mix.meters.borrow().reading(s.frame.as_ref(), id);
    let volume_target = Target::Volume(id);
    let hold_db = meter.hold_db();
    let peak = hold_db[0].max(hold_db[1]);
    let volume_db = channel.map_or_else(
        || s.song.doc().master().volume_db(),
        |(_, track)| track.volume_db(),
    );
    let volume = display_control(s, volume_target, volume_db.get());
    let pan_control = channel.map(|(_, track)| {
        let target = Target::Pan(track.id());
        (target, display_control(s, target, track.pan()), track)
    });
    let editing_pan = s
        .mix
        .entry
        .as_ref()
        .is_some_and(|entry| matches!(entry.target, Target::Pan(track) if Some(track) == id));
    #[cfg(feature = "workspace-experimental")]
    if pairs && let Some((index, track)) = channel {
        // The compact meter overview has only two points above its title.
        return detail::pair(s, track, index, &roving, g, h, t).child(
            el().absolute(0., 0.)
                .size(width - 1., 2.)
                .fill(color)
                .a11y_hidden(),
        );
    }
    let shape = paint_strip(
        h,
        g,
        color,
        selected,
        pan_control
            .as_ref()
            .filter(|_| !editing_pan)
            .map(|(_, control, _)| control.value()),
        master,
        t,
    );
    let (shape, scales) = console::rulers(shape, g, h, meter.available(), t);
    let shape = paint_fader(shape, g, &volume, color, t);
    let shape = paint_meter(shape, g, meter, master, t);
    let mut body = el()
        .key(format!("mix-strip-{key}"))
        .role("group")
        .label(if master {
            "Master output bus".to_owned()
        } else {
            format!("{name}, {} channel", kind.tag())
        })
        .size(width, h)
        .min_w(width)
        .child(canvas(shape).size(width, h).a11y_hidden())
        .child(scales);

    if let (Some(route), Some(layout)) = (routing, routing_layout)
        && layout.viewport_height > 0.0
    {
        body = body.child(
            routing_section(s, route, routing_expanded, layout, width, &roving, t)
                .absolute(7.0, ROUTE_Y),
        );
    }

    if let Some((i, track)) = channel {
        let track_id = track.id();
        let full_name = track.name().to_owned();
        let select_label = group::select_label(s, track);
        let help = format!(
            "{full_name}\n{} channel. Selects this channel in Arrange.",
            kind.tag()
        );
        #[cfg(feature = "workspace-experimental")]
        let badge = routing
            .filter(|_| routing_height == 0.)
            .and_then(|strip| routes::badge(s, strip, projection, name, t));
        #[cfg(feature = "workspace-experimental")]
        let name_width = g.name_width(badge.is_some());
        #[cfg(not(feature = "workspace-experimental"))]
        let name_width = g.name_width(false);
        #[cfg(feature = "workspace-experimental")]
        let (select_label, help) = if routing.is_some() {
            (
                format!("{select_label}. R opens sends and returns. I adds an insert"),
                format!("{help}\nShift + ←/→ selects a track · R sends and returns · I insert"),
            )
        } else {
            (select_label, help)
        };
        let header = el()
            .key(format!("mix-select-{key}"))
            .role("button")
            .label(select_label)
            .checked(selected)
            .size(width, HEADER_H)
            .fill(Color::TRANSPARENT)
            .hover_fill(t.text.alpha(0.035))
            .focus_ring(2.0, 1.0, t.text)
            .help(help);
        let mark_x = if kind == ChannelKind::Group { 28. } else { 8. };
        let compact_peak;
        let tag = if WORKSPACE && !g.sections.peak_visible && meter.clipped() {
            (console::clip_label(hold_db), t.danger)
        } else if WORKSPACE && !g.sections.peak_visible && !meter.available() {
            ("PK —", t.secondary)
        } else if WORKSPACE && !g.sections.peak_visible && peak > -60. {
            compact_peak = format!("PK {peak:.0}");
            (
                compact_peak.as_str(),
                if peak >= -6. { t.warning } else { t.text },
            )
        } else if kind == ChannelKind::Instrument {
            (kind.tag(), t.accent)
        } else {
            (kind.tag(), t.secondary)
        };
        let tag_x = mark_x + 38.;
        // The second header line belongs to the full name; compact docks
        // already have a routing shortcut there. Keep the group fold clear.
        let tag_min = if kind == ChannelKind::Group { 44. } else { 28. };
        let insert_w = if !WORKSPACE || routing_height == 0. {
            0.
        } else if width - tag_x >= 128. {
            72.
        } else if width - tag_x >= tag_min + 64. {
            52.
        } else {
            0.
        };
        let tag_width = width - tag_x - if insert_w > 0. { insert_w + 12. } else { 4. };
        let fx = track.devices().len();
        let tag_text = if WORKSPACE && insert_w == 0. && g.sections.peak_visible && fx > 0 {
            if tag_width >= 72. {
                format!("{} · {fx} FX", tag.0)
            } else if tag_width >= 54. && fx < 10 && kind != ChannelKind::Group {
                format!("{} {fx} FX", tag.0)
            } else {
                format!("{fx} FX")
            }
        } else {
            tag.0.to_owned()
        };
        body = body
            .child(
                text(tag_text)
                    .key(format!("mix-channel-tag-{key}"))
                    .font(if tag_width < 40. && insert_w == 0. {
                        MICRO
                    } else {
                        STRIP_META
                    })
                    .color(tag.1)
                    .w(tag_width)
                    .truncate_fade()
                    .absolute(tag_x, 8.0)
                    .a11y_hidden(),
            )
            .child(
                text(full_name.clone())
                    .key(format!("mix-channel-name-{key}"))
                    .font(TextStyle::new(if name_width >= 100. { 15. } else { 14. }, 700.).lh(18.))
                    .w(name_width)
                    .truncate()
                    .help_when_truncated(full_name.clone())
                    .color(t.text)
                    .absolute(NAME_X, 28.),
            )
            .child(
                roving_item(
                    s,
                    t.interactive_roving(header)
                        .on_press(move |s: &mut Studio| {
                            if let Some(index) = s
                                .song
                                .doc()
                                .tracks()
                                .iter()
                                .position(|track| track.id() == track_id)
                            {
                                s.select_track(index);
                            }
                        }),
                    MixerControlRow::Select,
                    MixerControlItem::Select(track_id),
                    &roving,
                    t,
                )
                .absolute(0.0, 0.0),
            )
            .child(group::mark(s, track, i, t).absolute(mark_x, 5.));
        #[cfg(feature = "workspace-experimental")]
        if insert_w > 0. {
            body = body.child(
                inserts::strip_button(s, track, insert_w, t).absolute(width - insert_w - 8., 4.),
            );
        }
        #[cfg(feature = "workspace-experimental")]
        if let Some(badge) = badge {
            body = body.child(badge.absolute(width - BADGE_RIGHT, 26.));
        }
        if kind == ChannelKind::Group {
            let folded = s.mix.folded_groups.contains(&track_id);
            body = body.child(
                roving_item(
                    s,
                    route_text_button(
                        format!("mix-group-fold-{track_id}"),
                        if folded {
                            format!("Expand group {full_name}")
                        } else {
                            format!("Fold group {full_name}")
                        },
                        if folded { "+" } else { "−" },
                        folded,
                        [18.0, 18.0],
                        "Hide or show the channels routed into this group. This changes only the mixer arrangement.".into(),
                        t,
                    )
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        set_group_fold(s, track_id, !folded);
                        tx.instant();
                    }),
                    MixerControlRow::Select,
                    MixerControlItem::GroupFold(track_id),
                    &roving,
                    t,
                )
                .absolute(5.0, 7.0),
            );
        }
        body = body
            .child(
                roving_item(
                    s,
                    switch_button(
                        track_id,
                        full_name.as_str(),
                        "Mute",
                        track.mute(),
                        [g.button_x, g.sections.button_y, g.button_w, BUTTON_H],
                        t,
                    ),
                    MixerControlRow::Switches,
                    MixerControlItem::Mute(track_id),
                    &roving,
                    t,
                )
                .absolute(g.button_x, g.sections.button_y),
            )
            .child(
                roving_item(
                    s,
                    switch_button(
                        track_id,
                        full_name.as_str(),
                        "Solo",
                        track.solo(),
                        [
                            g.button_x + g.button_w + g.button_gap,
                            g.sections.button_y,
                            g.button_w,
                            BUTTON_H,
                        ],
                        t,
                    ),
                    MixerControlRow::Switches,
                    MixerControlItem::Solo(track_id),
                    &roving,
                    t,
                )
                .absolute(g.button_x + g.button_w + g.button_gap, g.sections.button_y),
            );
    } else {
        let clips = s.frame.as_ref().map_or(0, |f| f.status.master_clip_count);
        let counter_missing = s
            .frame
            .as_ref()
            .is_none_or(|frame| s.lost || frame.device_lost || frame.status.fault_reset);
        let counter = if counter_missing {
            "—".into()
        } else {
            clips.to_string()
        };
        let counter_label = if counter_missing {
            "Device clip counter unavailable".into()
        } else {
            format!("{clips} clipped samples at the final device output")
        };
        let overload = !counter_missing && clips > 0;
        let silent = s.frame.as_ref().map_or(s.null, |frame| frame.null_audio);
        let detail = if pan_unavailable(s) {
            "Stereo · Offline"
        } else if silent && width < 160. {
            "Output off"
        } else if silent {
            "Stereo · Output off"
        } else {
            "Stereo · Device"
        };
        let compact = !g.sections.pan_visible;
        #[cfg(feature = "workspace-experimental")]
        if let Some(trend) = s.mix.history.view(width, compact, t) {
            body = body.child(trend);
        }
        body = body
            .child(
                text("Master")
                    .font(if compact { STRIP_LABEL } else { SECTION })
                    .color(t.accent)
                    .absolute(12., if compact { 3. } else { 8. }),
            )
            .child(
                text(detail)
                    .key("mix-master-output")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(12., if compact { 19. } else { 28. }),
            )
            .child(
                text("Clips")
                    .font(CAPTION)
                    .color(if overload { t.danger } else { t.secondary })
                    .absolute(12.0, g.sections.button_y + 4.0),
            )
            .child(
                text(counter)
                    .key("mix-master-device-clips")
                    .label(counter_label.clone())
                    .help(counter_label)
                    .font(NUMBER)
                    .color(if overload {
                        t.danger
                    } else if counter_missing {
                        t.secondary
                    } else {
                        t.text
                    })
                    .w(width - 68.)
                    .truncate_fade()
                    .absolute(56., g.sections.button_y + 4.),
            );
        if WORKSPACE && routing_height >= 56.0 {
            body = body.child(console::bridge(meter, width - 16., t).absolute(8., ROUTE_Y));
        }
        // Imported gain may exceed the fader travel. Use the graphical
        // value only during a gesture, including in the compact header.
        let gain = if volume.active() {
            volume.value()
        } else {
            volume_db.get()
        };
        let (caption, explanation, warning) = ceiling_caption(s.song.ctl.master_ceiling(), gain);
        body = body.child(
            text(caption)
                .key("mix-master-ceiling")
                .label(explanation.clone())
                .help(explanation)
                .font(NUMBER)
                .w((width - 22.).max(24.))
                .truncate_fade()
                .color(if warning { t.danger } else { t.secondary })
                .absolute(12.0, if compact { 35. } else { PAN_Y + 4. }),
        );
    }

    if let Some((target, pan, track)) = pan_control.filter(|_| g.sections.pan_visible) {
        let offline = pan_unavailable(s);
        let active = pan.active();
        let readout_x = pan_width(width) + 9.;
        let caption_x = if editing_pan { 8. } else { readout_x };
        let caption = if offline {
            "Offline"
        } else if editing_pan {
            "L −1   0   +1 R"
        } else if width >= 224. {
            "Pan · drag ↔"
        } else {
            "Pan ↔"
        };
        // Keep both the drag surface and the numeric target distinct even at
        // the 104-point pitch. Only the active text draft spans the whole row.
        body = body.child(
            el().absolute(caption_x, PAN_Y)
                .size(width - caption_x - 8., 16.)
                .center()
                .a11y_hidden()
                .child(
                    text(caption)
                        .key(format!("mix-pan-cue-{key}"))
                        .font(if width < 120. { STRIP_META } else { CAPTION })
                        .color(if offline {
                            t.warning
                        } else if active || editing_pan {
                            t.accent
                        } else {
                            t.secondary
                        }),
                ),
        );
        let pan_face = el()
            .size(pan_width(width), PAN_H)
            .radius(4.)
            .focus_ring(2.0, 1.0, t.text);
        let pan_face = if offline || editing_pan {
            pan_face
                .fill(if offline {
                    t.background.alpha(0.55)
                } else {
                    Color::TRANSPARENT
                })
                .help(if offline { PAN_OFFLINE } else { PAN_TYPE })
        } else {
            pan_face
                .cursor(rune::Cursor::ResizeEw)
                .fill(if active {
                    t.accent.alpha(0.18)
                } else {
                    Color::TRANSPARENT
                })
                .border(HAIRLINE, if active { t.accent } else { Color::TRANSPARENT })
                .hover_fill(if active {
                    t.accent.alpha(0.18)
                } else {
                    t.text.alpha(0.08)
                })
                .hover_border(if active { t.accent } else { t.secondary })
                .help(PAN_DRAG)
        };
        body = body.child(
            roving_item(
                s,
                rizzdaw_rune::bind_rune_composite_control!(
                    pan_face,
                    &pan,
                    format!("mix-pan-{}", track.id()),
                    format!("{} pan", track.name()),
                    Studio,
                    move |s: &mut Studio, input: Input, tx: &mut Tx| {
                        dispatch_input(s, target, mixer_binding_input(input), tx)
                    },
                    "mix-bank"
                )
                .touch_drag_axis(true)
                .on_drag(move |s: &mut Studio, d, tx| {
                    // Control integrates cumulative displacement, including
                    // the last Up sample. A press alone never changes pan.
                    let input = match d.phase {
                        rune::Phase::Down => Input::Down { travel: 200. },
                        rune::Phase::Up if d.cancelled() => Input::Cancel,
                        _ => Input::Drag {
                            dy: -d.dx,
                            fine: tx.mods().shift,
                            released: d.phase == rune::Phase::Up,
                        },
                    };
                    dispatch_input(s, target, input, tx);
                })
                .disabled(offline || editing_pan),
                MixerControlRow::Pan,
                MixerControlItem::Pan {
                    target,
                    readout: false,
                },
                &roving,
                t,
            )
            .absolute(5.0, PAN_Y),
        );
        body = body.child(value_control(
            s,
            target,
            &pan,
            ValueControlSpec {
                rect: [readout_x, PAN_Y + 16.0, width - readout_x - 8.0, 24.0],
                label: format!("{} pan", track.name()),
                row: MixerControlRow::Pan,
                item: MixerControlItem::Pan {
                    target,
                    readout: true,
                },
                entry_rect: Some([8.0, PAN_Y + 16.0, width - 16.0, 24.0]),
            },
            &roving,
            t,
        ));
    }

    let travel = g.travel();
    let volume_face = el()
        .size(g.fader_hit_width(), travel)
        .fill(Color::TRANSPARENT)
        .cursor(rune::Cursor::ResizeNs)
        .hover_fill(t.accent.alpha(0.06))
        .focus_ring(2.0, 1.0, t.text)
        .help("Drag up or down. Shift gives 10× finer movement. Click to focus for wheel steps. Double-click or Ctrl-click for unity (0 dB).");
    body = body.child(
        roving_item(
            s,
            rizzdaw_rune::bind_rune_composite_control!(
                volume_face,
                &volume,
                format!("mix-volume-{key}"),
                format!("{name} volume"),
                Studio,
                move |s: &mut Studio, input: Input, tx: &mut Tx| {
                    dispatch_input(s, volume_target, mixer_binding_input(input), tx)
                },
                "mix-bank"
            ),
            MixerControlRow::Volume,
            MixerControlItem::Volume {
                target: volume_target,
                readout: false,
            },
            &roving,
            t,
        )
        .absolute(g.fader_x - g.fader_hit_width() * 0.5, g.fader_top),
    );

    if g.sections.readout_visible {
        body = body.child(value_control(
            s,
            volume_target,
            &volume,
            ValueControlSpec {
                rect: footer.gain,
                label: format!("{name} volume"),
                row: MixerControlRow::VolumeReadout,
                item: MixerControlItem::Volume {
                    target: volume_target,
                    readout: true,
                },
                entry_rect: None,
            },
            &roving,
            t,
        ));
    }

    // The master already has a stereo bridge. Show both channel holds in the
    // reset button where they fit, retaining the exact latch's floor and side.
    let stereo = WORKSPACE && !master && meter.available() && width >= 152.;
    let value = if !meter.available() {
        "—".to_owned()
    } else if stereo {
        let [left, right] = hold_db.map(console::held_level);
        format!("L{left} R{right}")
    } else {
        console::held_level(peak)
    };
    let show_units = width >= if stereo { 192. } else { 128. };
    let status = if meter.clipped() {
        console::clip_label(hold_db)
    } else if meter.available() && show_units {
        "Peak dBFS"
    } else {
        "Peak"
    };
    let clear_label = if !meter.available() {
        format!(
            "{name} peak measurement unavailable · {}",
            rizz_vm::forge::peak::ClippingHoldState::Unavailable.accessibility_caption()
        )
    } else if meter.clipped() {
        format!("Clear {name} peak hold and clip indicator: {value} dBFS, clipping held · {status}")
    } else if peak > -60.0 {
        format!("Clear {name} peak hold and clip indicator: {value} dBFS")
    } else {
        format!("Clear {name} peak hold and clip indicator: no peak held")
    };
    let clear = el()
        .key(format!("mix-peak-{key}"))
        .role("button")
        .label(clear_label)
        .size(footer.peak_w, 24.)
        .center()
        .radius(3.0)
        .border(
            HAIRLINE,
            if meter.clipped() {
                t.danger
            } else if meter.available() {
                t.stroke.alpha(0.58)
            } else {
                Color::TRANSPARENT
            },
        )
        .fill(if meter.clipped() {
            t.danger.alpha(0.11)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(t.text.alpha(0.04))
        .focus_ring(2.0, 1.0, t.text)
        .help(if meter.available() {
            "Held peaks in dBFS. Clear the peak-hold markers and acknowledge the clip indicator."
        } else {
            "Peak measurement is unavailable on this bus; there is nothing stale to clear."
        })
        .child(footer.peak_caption(&key, status, value, stereo, meter, t));
    if g.sections.peak_visible {
        body = body.child(
            roving_item(
                s,
                t.interactive_roving(clear).on_press(move |s: &mut Studio| {
                    #[cfg(feature = "workspace-experimental")]
                    if id.is_none() {
                        s.mix.history.reset();
                    }
                    if let Some(meter) = s.mix.meters.get_mut().buses.get_mut(&id) {
                        meter.reset();
                    }
                }),
                MixerControlRow::Peak,
                MixerControlItem::Peak { bus: id },
                &roving,
                t,
            )
            .absolute(footer.peak_x, g.sections.peak_y),
        );
    }
    body
}

fn mixer_strip_order(tracks: &[Arc<Track>], folded: &HashSet<TrackId>) -> Vec<MixerStrip> {
    let (channels, returns) = arrange_mixer_channels(tracks, folded);
    channels
        .into_iter()
        .chain(returns)
        .map(|index| MixerStrip::Track(tracks[index].id()))
        .chain(std::iter::once(MixerStrip::Master))
        .collect()
}

fn resolve_mixer_cursor(s: &Studio, order: &[MixerStrip]) -> Option<MixerStrip> {
    if let Some(cursor) = s.mix.cursor.filter(|cursor| order.contains(cursor)) {
        return Some(cursor);
    }
    if let Some(selected) = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .map(|track| MixerStrip::Track(track.id()))
        .filter(|selected| order.contains(selected))
    {
        return Some(selected);
    }
    order.first().copied()
}

struct MixerContext<'a> {
    group: bool,
    #[cfg(feature = "workspace-experimental")]
    points: Option<[usize; 3]>,
    route: Option<&'a RoutingStrip>,
    expanded: bool,
    layout: Option<RoutingLayout>,
}

fn mixer_context<'a>(
    tracks: &[Arc<Track>],
    routing_strips: &'a [RoutingStrip],
    expanded_sends: &HashSet<TrackId>,
    strip: MixerStrip,
    strip_height: f32,
) -> Option<MixerContext<'a>> {
    let MixerStrip::Track(id) = strip else {
        return Some(MixerContext {
            group: false,
            #[cfg(feature = "workspace-experimental")]
            points: None,
            route: None,
            expanded: false,
            layout: None,
        });
    };
    let track = tracks.iter().find(|track| track.id() == id)?;
    let patch = v2::Patch::read(track.as_ref()).ok();
    let group = patch
        .as_ref()
        .is_some_and(|patch| patch.role == v2::Role::Group);
    let route = routing_strips.iter().find(|strip| strip.track == id);
    let expanded = expanded_sends.contains(&id);
    let layout = route.map(|strip| routing_layout(strip, expanded, strip_height));
    Some(MixerContext {
        group,
        #[cfg(feature = "workspace-experimental")]
        points: patch.as_ref().map(point::counts),
        route,
        expanded,
        layout,
    })
}

struct ActiveControl {
    #[cfg(feature = "workspace-experimental")]
    points: Option<[usize; 3]>,
    row: MixerControlRow,
    item: MixerControlItem,
    columns: usize,
    rows: Vec<MixerControlRow>,
}

fn resolve_mixer_control(
    tracks: &[Arc<Track>],
    routing_strips: &[RoutingStrip],
    expanded_sends: &HashSet<TrackId>,
    strip: MixerStrip,
    desired_row: MixerControlRow,
    desired_column: usize,
    strip_height: f32,
) -> Option<ActiveControl> {
    let context = mixer_context(tracks, routing_strips, expanded_sends, strip, strip_height)?;
    let rows = control_rows(
        matches!(strip, MixerStrip::Master),
        context.route,
        context.expanded,
        context.layout,
    );
    let row = if rows.contains(&desired_row) {
        desired_row
    } else if rows.contains(&MixerControlRow::Volume) {
        MixerControlRow::Volume
    } else {
        *rows.first()?
    };
    let roving = StripRoving {
        active_strip: strip,
        strip,
        rows: &rows,
        strip_position: 0,
        group: context.group,
        route: context.route,
        expanded: context.expanded,
        layout: context.layout,
    };
    let count = roving.item_count(row).max(1);
    let column = desired_column.min(count - 1);
    let item = roving.item_at(row, column)?;
    Some(ActiveControl {
        #[cfg(feature = "workspace-experimental")]
        points: context.points,
        row,
        item,
        columns: count,
        rows,
    })
}

fn move_mixer_cursor(s: &mut Studio, strip: MixerStrip, tx: &mut Tx) {
    s.mix.cursor = Some(strip);
    let key = format!("mix-strip-{}", strip.key_part());
    if let MixerStrip::Track(id) = strip
        && let Some(index) = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|track| track.id() == id)
    {
        s.select_track(index);
    }
    tx.scroll_into_view(key);
    tx.instant();
}

fn set_group_fold(s: &mut Studio, track: TrackId, folded: bool) {
    if folded {
        s.mix.folded_groups.insert(track);
    } else {
        s.mix.folded_groups.remove(&track);
    }
}

fn activate_mixer_item(s: &mut Studio, item: MixerControlItem, tx: &mut Tx) {
    match item {
        MixerControlItem::AddReturn => open_routing_popup(s, RoutingPopup::AddReturn, tx),
        MixerControlItem::Select(track) => {
            if let Some(index) = s
                .song
                .doc()
                .tracks()
                .iter()
                .position(|candidate| candidate.id() == track)
            {
                s.select_track(index);
            }
        }
        MixerControlItem::GroupFold(track) => {
            let folded = s.mix.folded_groups.contains(&track);
            set_group_fold(s, track, !folded);
        }
        MixerControlItem::Pan { target, .. } | MixerControlItem::Volume { target, .. } => {
            // The bank header owns the field whenever its strip row is hidden.
            dispatch_input(s, target, Input::Enter, tx);
        }
        MixerControlItem::Mute(track) => {
            if let Some(track) = s.song.doc().track(track) {
                let id = track.id();
                let value = !track.mute();
                s.run(|c| c.set_mute(id, value));
            }
        }
        MixerControlItem::Solo(track) => {
            if let Some(track) = s.song.doc().track(track) {
                let id = track.id();
                let value = !track.solo();
                s.run(|c| c.set_solo(id, value));
            }
        }
        MixerControlItem::SendTarget { track, index }
        | MixerControlItem::SendAdd { track, index } => {
            if let Some(strip) = routing_strip(s, track) {
                sends::open(s, &strip, index, tx);
            }
        }
        MixerControlItem::SendLevel { target } => {
            dispatch_routing_input(s, target, Input::Enter, tx);
        }
        MixerControlItem::SendExpander { track } => {
            if !s.mix.expanded_sends.remove(&track) {
                s.mix.expanded_sends.insert(track);
            }
        }
        MixerControlItem::Duck { track } => {
            open_routing_popup(s, RoutingPopup::Duck { track }, tx);
        }
        MixerControlItem::Peak { bus } => {
            #[cfg(feature = "workspace-experimental")]
            if bus.is_none() {
                s.mix.history.reset();
            }
            // Same baseline as the pointer reset: an ongoing overload remains
            // measured, even when no new serial arrives before the next draw.
            #[cfg(feature = "workspace-experimental")]
            if let Some(meter) = s.mix.meters.get_mut().buses.get_mut(&bus) {
                meter.reset();
            }
            #[cfg(not(feature = "workspace-experimental"))]
            s.mix.meters.get_mut().buses.remove(&bus);
        }
    }
    tx.instant();
}

#[cfg(feature = "workspace-experimental")]
fn focus_on_entry(s: &mut Studio, tx: &mut Tx) {
    // A restored lower panel shares the window with Arrange. Keep its initial
    // focus, and let the tab toolbar keep roving after Enter activates a tab.
    let keyboard_dock = s.bottom_tab_visible(crate::layout::BottomTab::Mixer)
        && tx.focus_visible()
        && tx.focused() != Some("bottom-tabs");
    if (s.page == crate::Page::Mixer || keyboard_dock) && can_focus_bank(s, tx) {
        tx.focus("mix-bank", true);
    }
}

pub(super) fn can_focus_bank(s: &Studio, tx: &Tx) -> bool {
    crate::float::Panel::from_window_key(tx.window_key()).is_none()
        && !crate::local_keyboard(s, tx)
        && !s.link.open
        && !s.menus.is_open()
        && !s.edit.context.is_open()
        && s.tour.is_none()
        && !busy(s)
}

fn bank_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx, strip_height: f32) -> bool {
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo {
        return false;
    }
    // Exact-entry fields are transient focusable descendants of the composite.
    // Their editing keys must never be reinterpreted as roving navigation.
    if s.mix.entry.is_some() || s.mix.routing_entry.is_some() {
        return false;
    }
    if event.key == Key::Enter && tx.key_repeat() {
        return true;
    }
    if event.key == Key::Escape && finish_wheel(s, Input::WheelCancel, tx) {
        return true;
    }
    if group::shortcut(s, event, tx) {
        return true;
    }
    #[cfg(feature = "workspace-experimental")]
    if matches!(&event.key, Key::Text(k) if k.eq_ignore_ascii_case("r")) {
        routes::open(s, tx);
        return true;
    }
    #[cfg(feature = "workspace-experimental")]
    if matches!(&event.key, Key::Text(k) if k.eq_ignore_ascii_case("p")) {
        point::open(s, tx);
        return true;
    }
    #[cfg(feature = "workspace-experimental")]
    if matches!(&event.key, Key::Text(k) if k.eq_ignore_ascii_case("i")) {
        let order = mixer_strip_order(s.song.doc().tracks(), &s.mix.folded_groups);
        if let Some(MixerStrip::Track(id)) = resolve_mixer_cursor(s, &order) {
            let binding = precision::Binding::for_strip(s, MixerStrip::Track(id));
            inserts::open(s, binding, tx);
        }
        return true;
    }
    if let Key::Text(text) = &event.key {
        let mute = text.eq_ignore_ascii_case("m");
        let solo = text.eq_ignore_ascii_case("s");
        if mute || solo {
            // Resolve the strip the roving cursor actually sits on — never the
            // arrangement selection, which clicking a strip control does not
            // move. Unsupported targets (Master) consume the shortcut without
            // editing any track.
            let order = mixer_strip_order(s.song.doc().tracks(), &s.mix.folded_groups);
            let Some(MixerStrip::Track(id)) = resolve_mixer_cursor(s, &order) else {
                return true;
            };
            let Some(track) = s.song.doc().tracks().iter().find(|track| track.id() == id) else {
                return true;
            };
            let value = if mute { !track.mute() } else { !track.solo() };
            s.run(|c| {
                if mute {
                    c.set_mute(id, value)
                } else {
                    c.set_solo(id, value)
                }
            });
            return true;
        }
    }
    let order = mixer_strip_order(s.song.doc().tracks(), &s.mix.folded_groups);
    let Some(cursor) = resolve_mixer_cursor(s, &order) else {
        return false;
    };
    let routing_strips = s.song.ctl.mixer_strips();
    let active = resolve_mixer_control(
        s.song.doc().tracks(),
        &routing_strips,
        &s.mix.expanded_sends,
        cursor,
        s.mix.control_row,
        s.mix.control_column,
        strip_height,
    );
    let Some(active) = active else {
        return false;
    };
    s.mix.cursor = Some(cursor);

    if matches!(event.key, Key::Left | Key::Right) && !event.mods.shift {
        // A send has two cells. Cross between them before leaving the strip;
        // Right from gain still moves to the next track during a held edit.
        let column = usize::from(event.key == Key::Right);
        let paired_send = matches!(
            active.row,
            MixerControlRow::Send(_) | MixerControlRow::SendControl
        ) && active.columns == 2
            && s.mix.control_column != column;
        if active.row == MixerControlRow::Switches || paired_send {
            s.mix.control_column = column;
            tx.instant();
            return true;
        }
    }

    let position = order.iter().position(|strip| *strip == cursor).unwrap_or(0);
    let last = order.len() - 1;
    match event.key {
        Key::Left | Key::Right | Key::Home | Key::End => {
            let target = match event.key {
                Key::Left => position.saturating_sub(1),
                Key::Right => (position + 1).min(last),
                Key::Home => 0,
                Key::End => last,
                _ => unreachable!(),
            };
            if target != position {
                if event.mods.shift && matches!(event.key, Key::Left | Key::Right) {
                    // A direct track selection always lands on a mounted cell,
                    // even when the next channel has fewer sends.
                    s.mix.control_row = if order[target] == MixerStrip::Master {
                        MixerControlRow::Volume
                    } else {
                        MixerControlRow::Select
                    };
                    s.mix.control_column = 0;
                }
                move_mixer_cursor(s, order[target], tx);
            } else {
                tx.instant();
            }
            true
        }
        Key::Up | Key::Down => {
            let row_position = active
                .rows
                .iter()
                .position(|row| *row == active.row)
                .unwrap_or(0);
            let target = if event.key == Key::Up {
                row_position.saturating_sub(1)
            } else {
                (row_position + 1).min(active.rows.len() - 1)
            };
            s.mix.control_row = active.rows[target];
            // Reveal the newly active row: expanded send rows live inside the
            // strip's own scroll container, so moving onto one must scroll it
            // into view rather than leave the virtual cursor on clipped content.
            if let Some(next) = resolve_mixer_control(
                s.song.doc().tracks(),
                &routing_strips,
                &s.mix.expanded_sends,
                cursor,
                s.mix.control_row,
                s.mix.control_column,
                strip_height,
            ) {
                tx.scroll_into_view(next.item.key());
            }
            tx.instant();
            true
        }
        Key::Enter => {
            activate_mixer_item(s, active.item, tx);
            true
        }
        Key::PageUp | Key::PageDown => {
            // The cursor can move while the key is held. Repeats and release
            // belong to the first control, for one commit at physical key-up.
            let owner = s.mix.page_owner.unwrap_or(active.item);
            let input = Input::Key {
                steps: if event.key == Key::PageUp { 10 } else { -10 },
                fine: event.mods.shift,
            };
            if owner.adjust(s, input, tx) {
                s.mix.page_owner = Some(owner);
                return true;
            }
            let target = if event.key == Key::PageUp {
                position.saturating_sub(8)
            } else {
                (position + 8).min(last)
            };
            if target != position {
                move_mixer_cursor(s, order[target], tx);
            }
            true
        }
        _ => false,
    }
}

pub fn view(s: &Studio, w: f32, h: f32) -> El {
    let t = match s.style {
        Style::Precision => Direction::Precision,
        Style::Instrument => Direction::Instrument,
        Style::Minimal => Direction::Technical,
    }
    .tokens();
    s.mix
        .meters
        .borrow_mut()
        .update(s.frame.as_ref().filter(|_| !s.lost));
    let tracks = s.song.doc().tracks();
    let projection = bank::Projection::for_view(s);
    let channel_indices = &projection.channels;
    let bus_indices = &projection.returns;
    let mode = width_mode(w);
    let master_w = master_width(mode.strip_width(), mode);
    let gutter = BANK_GUTTER;
    // Both banks scroll independently. A minimum on the channel viewport
    // after reserving returns used to push the pinned master out of a split.
    let available_w = (w - master_w - gutter - 2.0 * t.inset).max(1.0);
    let bus_gap = if bus_indices.is_empty() || channel_indices.is_empty() {
        0.0
    } else {
        gutter
    };
    let slots = channel_indices.len() + bus_indices.len();
    // An empty slot already covers the separator when a first return is added.
    let pitch_room = if WORKSPACE && slots >= MIN_BANK_SLOTS {
        w - bus_gap
    } else {
        w
    };
    let strip_w = strip_width(mode, pitch_room, slots, t.inset);
    // Keep the 32-point actions intact on short consoles, returning the
    // extra space to the bank. Restore padding gradually on taller panels.
    let padding = if WORKSPACE {
        ((h - 430.) / 120.).clamp(0., 1.)
    } else {
        1.
    };
    let top = 36. + (20. * padding).round();
    let bottom = 6. + ((t.inset - 6.) * padding).round();
    let strip_h = (h - top - bottom).max(1.);
    let routing_height = projection.routing_height(strip_h);
    let selected_key = tracks
        .get(s.track)
        .map(|track| format!("mix-strip-{}", track.id()));
    let strip_order = &projection.order;
    let active_strip = resolve_mixer_cursor(s, strip_order).unwrap_or(MixerStrip::Master);
    let active_control = resolve_mixer_control(
        tracks,
        &projection.routes,
        &s.mix.expanded_sends,
        active_strip,
        s.mix.control_row,
        s.mix.control_column,
        strip_h,
    );
    let precision = precision::target(s, active_control.as_ref(), strip_h);
    let active_key = if let Some(target) = precision {
        Some(if s.mix.entry.is_some() {
            entry_key(target)
        } else {
            precision::key(target)
        })
    } else {
        active_control.as_ref().map(|control| control.item.key())
    };
    let row_count = projection.row_count(strip_h);
    // Each visual strip occupies a sparse pair of grid columns so two-item
    // rows (pan/readout, mute/solo, send target/level) have distinct cells.
    let column_count = strip_order.len().max(1) * 2;

    let count = group::count(s);
    let group_w = if count > 0 { 90. } else { 0. };
    let show_nav = WORKSPACE
        && strip_h >= 88.0
        && w >= 240.0
        && w - 2. * t.inset >= 166. + group_w + if precision.is_some() { 108. } else { 88. };
    let offer_detail = show_nav && w - 2. * t.inset >= 552.;
    let detail_w = w - 2.0 * t.inset - 244.0 - group_w;
    #[cfg(feature = "workspace-experimental")]
    let show_detail = offer_detail && s.mix.detail.open;
    #[cfg(not(feature = "workspace-experimental"))]
    let show_detail = false;
    #[cfg(feature = "workspace-experimental")]
    let pairs = detail::overview(s, show_detail, strip_h);
    #[cfg(feature = "workspace-experimental")]
    let strip_w = if show_detail && slots <= MAX_FLEX_SLOTS && !channel_indices.is_empty() {
        detail::fit_card(
            strip_w,
            mode.strip_width(),
            slots,
            available_w - bus_gap,
            strip_h,
        )
    } else {
        strip_w
    };
    let bus_content_w = bus_indices.len() as f32 * strip_w;
    let bus_cap = if channel_indices.is_empty() {
        available_w
    } else {
        (available_w * 0.4).min((available_w - bus_gap - strip_w).max(available_w * 0.25))
    };
    let bus_bank_w = bus_content_w.min(bus_cap);
    let bank_w = (available_w - bus_bank_w - bus_gap).max(0.0);
    let channel_keys = projection.clone();
    let channel_bank_data = projection.clone();
    let strips = row()
        .key("mix-strips")
        .h_full()
        .virtual_overscan(1.0, 0.5)
        .virtual_cols(
            channel_indices.len(),
            strip_w,
            move |s: &Studio, i| {
                let doc_index = channel_keys.channels[i];
                format!("mix-strip-{}", s.song.doc().tracks()[doc_index].id()).into()
            },
            move |s: &Studio, i| {
                let doc_index = channel_bank_data.channels[i];
                let track = &s.song.doc().tracks()[doc_index];
                strip(
                    s,
                    Some((doc_index, track)),
                    &channel_bank_data,
                    StripSpec {
                        width: strip_w,
                        height: strip_h,
                        position: i,
                        active: active_strip,
                        routing_height,
                        #[cfg(feature = "workspace-experimental")]
                        pairs,
                    },
                    t,
                )
            },
        )
        .reveal_selected(true)
        .virtual_selected_row(selected_key.as_deref());
    let channel_bank = row()
        .key("mix-channel-scroll")
        .size(bank_w, strip_h)
        .scroll_x()
        .scroll_x_wheel(true)
        .scroll_edge_fade(18.0)
        .focusable(false)
        .child(strips);

    let channel_count = channel_indices.len();
    let bus_keys = projection.clone();
    let bus_bank_data = projection.clone();
    let bus_strips = row()
        .key("mix-bus-strips")
        .h_full()
        .virtual_overscan(1.0, 0.5)
        .virtual_cols(
            bus_indices.len(),
            strip_w,
            move |s: &Studio, i| {
                let doc_index = bus_keys.returns[i];
                format!("mix-strip-{}", s.song.doc().tracks()[doc_index].id()).into()
            },
            move |s: &Studio, i| {
                let doc_index = bus_bank_data.returns[i];
                let track = &s.song.doc().tracks()[doc_index];
                strip(
                    s,
                    Some((doc_index, track)),
                    &bus_bank_data,
                    StripSpec {
                        width: strip_w,
                        height: strip_h,
                        position: channel_count + i,
                        active: active_strip,
                        routing_height,
                        #[cfg(feature = "workspace-experimental")]
                        pairs,
                    },
                    t,
                )
            },
        )
        .reveal_selected(true)
        .virtual_selected_row(selected_key.as_deref());
    let bus_bank = row()
        .key("mix-bus-bank")
        .role("group")
        .label("Echo, room and return strips. Wheel scrolls horizontally.")
        .size(bus_bank_w, strip_h)
        .scroll_x()
        .scroll_x_wheel(true)
        .scroll_edge_fade(18.0)
        .focusable(false)
        .child(bus_strips);
    let sends_hidden = !projection.routes.is_empty() && routing_budget(strip_h) == 0.0;
    let bus_present = !bus_indices.is_empty();
    let bus_x = t.inset + bank_w + bus_gap;
    let master_x = bus_x + bus_bank_w + gutter;
    let console_w = (bank_w + bus_gap + bus_bank_w + gutter + master_w).min(w - 2.0 * t.inset);
    let master_position = strip_order.len() - 1;
    let master_strip = strip(
        s,
        None,
        &projection,
        StripSpec {
            width: master_w,
            height: strip_h,
            position: master_position,
            active: active_strip,
            routing_height,
            #[cfg(feature = "workspace-experimental")]
            pairs: false,
        },
        t,
    );
    let master_rows = control_rows(true, None, false, None);
    let add_roving = StripRoving {
        active_strip,
        strip: MixerStrip::Master,
        rows: &master_rows,
        strip_position: master_position,
        group: false,
        route: None,
        expanded: false,
        layout: None,
    };
    let add_return = roving_item(
        s,
        route_action(
            "mix-add-return".into(),
            "Create a new return or group without connecting a send".into(),
            "+ Return",
            [76.0, if WORKSPACE { 24. } else { 22. }],
            if WORKSPACE {
                "Add a return or group. Select the source channel, then open Sends & returns (R) → + Send."
            } else if sends_hidden {
                "Add a return or group. Make Mixer taller to show + Send on the source channel."
            } else {
                "Add a Reverb, Delay or empty return, or a group. On the source channel, choose + Send → Post-fader → destination."
            }.into(),
            t,
        )
        .on_press(|s: &mut Studio, tx: &mut Tx| open_routing_popup(s, RoutingPopup::AddReturn, tx)),
        MixerControlRow::AddReturn,
        MixerControlItem::AddReturn,
        &add_roving,
        t,
    );
    // The optional readout replaces the title and hint, never a strip. Reserve
    // separate header slots for Meters, Bank and + Return, left to right.
    // When possible, keep the stereo header next to the compact editor.
    // The smallest useful stereo readout needs 308 points on its own.
    let meter_width = if !show_detail || detail_w < 308. {
        0.
    } else if precision.is_none() {
        detail_w
    } else if detail_w >= 436. {
        detail_w - 128.
    } else {
        0.
    };
    let shortcuts = if WORKSPACE {
        " R opens sends and returns. I opens inserts."
    } else {
        ""
    };
    let mut bank = row()
        .key("mix-bank")
        .role("grid")
        .label(format!("Mixer strips. Shift plus Left or Right selects a track. Up and Down move through controls; Left and Right choose mute or solo, send destination or gain. Enter activates; Page Up and Page Down adjust values.{shortcuts} {count} marked. X toggles a strip, G adjusts marked strips, Escape clears marks."))
        .row_count(row_count)
        .column_count(column_count)
        .size(console_w, strip_h)
        .focusable(true)
        .on_wheel(|s: &mut Studio, w, tx| {
            // A burst can end over the space between strips.
            if w.cancelled {
                finish_wheel(s, Input::WheelCancel, tx)
            } else {
                w.phase == rune::GesturePhase::Ended && finish_wheel(s, Input::WheelEnd, tx)
            }
        })
        .on_key(move |s: &mut Studio, event, tx| bank_key(s, event, tx, strip_h))
        .on_key_up(|s: &mut Studio, event, tx| {
            matches!(event.key, Key::PageUp | Key::PageDown)
                && s.mix
                    .page_owner
                    .take()
                    .is_some_and(|owner| owner.adjust(s, Input::KeyUp, tx))
        })
        .on_focus_change(|s: &mut Studio, focused, tx| {
            if !focused {
                finish_wheel(s, Input::WheelCancel, tx);
                if let Some(owner) = s.mix.page_owner.take() {
                    owner.adjust(s, Input::Cancel, tx);
                }
            }
        });
    #[cfg(feature = "workspace-experimental")]
    if show_nav {
        bank = bank.on_key_preview(move |s: &mut Studio, event, tx| {
            (offer_detail && detail::shortcut(s, event, tx)) || navigator::shortcut(s, event, tx)
        });
    }
    if let Some(active_key) = active_key {
        bank = bank.active_descendant(active_key);
    }
    bank = bank.child(channel_bank.absolute(0.0, 0.0));
    if bus_present {
        bank = bank.child(bus_bank.absolute(bank_w + bus_gap, 0.0));
    }
    let add_x = (w - t.inset - 76.0).max(t.inset) - t.inset;
    let header_space = if offer_detail {
        244.0
    } else if show_nav {
        166.0
    } else {
        92.0
    } + group_w;
    if let Some(target) = precision {
        let x = if meter_width > 0. {
            meter_width + 12.
        } else {
            0.
        };
        let width = (w - 2. * t.inset - header_space - x).clamp(1., 340.);
        bank = bank.child(precision::header(s, target, width, t).absolute(x, -(top + 24.) / 2.));
    }
    let bank = bank
        .child(master_strip.absolute(master_x - t.inset, 0.0))
        .child(add_return.absolute(add_x, -(top + 24.) / 2.));

    let mut root = el()
        .key("mix-panel")
        .role("group")
        .label("Mixer")
        .size(w, h)
        .fill(t.background)
        .child(
            el().absolute(t.inset, top)
                .size(console_w, strip_h)
                .fill(t.panel)
                .a11y_hidden(),
        )
        .child(bank.absolute(t.inset, top))
        .child(
            el().absolute(t.inset + bank_w + 2.0, top)
                .size(1.0, strip_h)
                .fill(t.stroke)
                .a11y_hidden(),
        );
    if count > 0 {
        root = root.child(
            group::trigger(s, count, t).absolute(w - t.inset - header_space, (top - 24.) / 2.),
        );
    }
    // The compact pan/gain readout replaces the title. Keep routing alongside
    // it when room permits, without shifting the active editor or meter view.
    #[cfg(feature = "workspace-experimental")]
    if !show_detail
        && precision.is_some()
        && s.mix.entry.is_none()
        && let MixerStrip::Track(id) = active_strip
        && let Some(strip) = projection.route(id)
    {
        let x = 340. + 10.;
        let width = (console_w - header_space - x).min(420.);
        if width >= 88. {
            root = root.child(
                routes::trigger(s, strip, &projection, width, t)
                    .absolute(t.inset + x, (top - 32.) / 2.),
            );
        }
    }
    if !show_detail && precision.is_none() {
        const KEY_HINT_W: f32 = 156.;
        let mut title_space = header_space;
        if WORKSPACE && console_w - header_space >= 300. {
            title_space += 84.;
            #[cfg(feature = "workspace-experimental")]
            {
                root = root.child(
                    point::trigger(s, active_control.as_ref().and_then(|c| c.points), t)
                        .absolute(w - t.inset - title_space, (top - 24.) / 2.),
                );
                if console_w - title_space >= 300.
                    && let MixerStrip::Track(id) = active_strip
                    && let Some(track) = s.song.doc().track(id)
                {
                    let room = console_w - title_space;
                    let width = if room >= 512. {
                        // Full routing caption, two-line key guide and three gaps.
                        (room - 258. - KEY_HINT_W - 3. * 8.).clamp(184., 300.)
                    } else {
                        76.
                    };
                    let height = if width >= 184. { 32. } else { 24. };
                    title_space += width + 8.;
                    root = root.child(
                        inserts::trigger(s, track, width, t)
                            .absolute(w - t.inset - title_space, (top - height) / 2.),
                    );
                }
            }
        }
        let title = text(format!("Mixer   /   {} channels", tracks.len()))
            .font(SECTION)
            .color(t.text);
        let title = if show_nav || count > 0 {
            title
                .w((w - 2.0 * t.inset - title_space).clamp(0.0, 202.0))
                .truncate_fade()
        } else {
            title
        };
        let hint_x = 210.;
        let title = title.absolute(t.inset, (top - 20.) * 0.5);
        #[cfg(feature = "workspace-experimental")]
        let (title, hint_x) = if let MixerStrip::Track(id) = active_strip
            && let Some(strip) = projection.route(id)
            && console_w - title_space >= 88.
        {
            // Keep a visible gap even when both action cards fill the header.
            // At 1024 pt reserve a two-line track shortcut between the cards.
            let room = console_w - title_space;
            let reserve = if room >= 176. + KEY_HINT_W + 16. {
                KEY_HINT_W + 16.
            } else if room >= 320. {
                96.
            } else {
                8.
            };
            let width = (room - reserve).clamp(88., 420.);
            (
                routes::trigger(s, strip, &projection, width, t)
                    .absolute(t.inset, (top - 32.) / 2.),
                width + 8.,
            )
        } else {
            (title, hint_x)
        };
        root = root.child(title);
        let hint_width = console_w - hint_x - title_space - if WORKSPACE { 8. } else { 0. };
        let group_hint = "X toggle mark · G adjust gain and pan · Esc clear marks";
        if WORKSPACE && hint_width >= 80. {
            let (short, hint) = if count > 0 {
                ("X Mark · G Mix · Esc Clear".into(), group_hint)
            } else if pan_unavailable(s) {
                ("Pan offline · Settings".into(), PAN_OFFLINE)
            } else if let Some(control) = &active_control {
                let (action, help) = control.item.key_hints();
                (format!("↑/↓ Control · Enter: {action}"), help)
            } else {
                ("↑/↓ Control".into(), "↑/↓ Control · Enter to activate")
            };
            let (keys, action) = if hint_width >= 300. {
                ("Shift + ←/→ Track   ·   ↑/↓ Control", hint.to_owned())
            } else if hint_width >= KEY_HINT_W {
                ("Shift + ←/→ Track", short)
            } else {
                ("Shift + ←/→", "Select track".to_owned())
            };
            let x = t.inset + hint_x;
            let y = (top - 32.) / 2.;
            root = root
                .child(
                    text(keys)
                        .key("mix-track-keys")
                        .font(CAPTION)
                        .color(t.secondary)
                        .absolute(x, y),
                )
                .child(
                    text(action)
                        .key("mix-track-hint")
                        .font(CAPTION)
                        .color(t.secondary)
                        .w(hint_width)
                        .truncate_fade()
                        .help(hint)
                        .absolute(x, y + 16.),
                );
        } else if !WORKSPACE {
            let hint = if count > 0 {
                group_hint
            } else if pan_unavailable(s) {
                PAN_OFFLINE
            } else if sends_hidden && !Sections::for_height(strip_h).pan_visible {
                "Make Mixer taller to show + Send rows · Pan: ↓ then Enter to type · Page Up/Down to adjust"
            } else if !Sections::for_height(strip_h).pan_visible {
                "Pan: select a channel, then ↓ · Enter to type · Page Up/Down to adjust · Shift fine"
            } else if active_control
                .as_ref()
                .is_some_and(|c| c.row == MixerControlRow::Pan)
            {
                "Pan: Enter to type · Double-click to reset"
            } else if sends_hidden {
                "Make Mixer taller to show + Send rows · Choose Post-fader, then a return"
            } else {
                "Pan: drag left/right · click value for -1 to +1 · double-click for centre · X mark · G group mix · M mute · S solo · ←/→ channel · Shift fine"
            };
            root = root.child(
                text(hint)
                    .font(CAPTION)
                    .color(t.secondary)
                    .help_when_truncated(hint)
                    .w(hint_width.max(0.0))
                    .truncate_fade()
                    .absolute(t.inset + hint_x, (top - 16.) / 2.),
            );
        }
    }
    #[cfg(feature = "workspace-experimental")]
    if offer_detail {
        root = root.child(
            detail::trigger(t, show_detail).absolute(t.inset + add_x - 156.0, (top - 24.) / 2.),
        );
        if meter_width > 0. {
            root = root.child(
                detail::view(s, active_strip, meter_width, t).absolute(t.inset, (top - 32.0) * 0.5),
            );
        }
        if show_detail {
            // The optional trim card stays clear of both scrolling banks.
            let used = channel_count as f32 * strip_w;
            if let Some(card) = detail::strip_card(s, active_strip, bank_w - used, strip_h, t) {
                root = root.child(card.absolute(t.inset + used + 8., top + 8.));
            }
        }
    }
    if bus_present {
        root = root.child(
            el().absolute(master_x - gutter + 2.0, top)
                .size(1.0, strip_h)
                .fill(t.stroke)
                .a11y_hidden(),
        );
    }
    #[cfg(feature = "workspace-experimental")]
    if show_nav {
        root = root.child(navigator::trigger(t).absolute(t.inset + add_x - 78.0, (top - 24.) / 2.));
        if let Some(panel) = navigator::overlay(s, &projection, w, h, top, t) {
            root = root.child(panel);
        }
    }
    #[cfg(feature = "workspace-experimental")]
    if let Some(editor) = send_entry::overlay(s, w, h, t) {
        root = root.child(editor);
    }
    root = root.child(routing_overlay(s, w, h, t, &projection.routes));
    let group_editor = group::editor(s, w, h, t);
    #[cfg(feature = "workspace-experimental")]
    let point_editor = point::editor(s, w, h, t);
    // Only request focus in the commit that mounts this Mixer. A later frame
    // can belong to an editor, popup or another pane entirely.
    #[cfg(feature = "workspace-experimental")]
    if group_editor.is_none() && point_editor.is_none() {
        root = root.on_mount(focus_on_entry);
    }
    if let Some(editor) = group_editor {
        root = root.child(editor);
    }
    #[cfg(feature = "workspace-experimental")]
    if let Some(editor) = point_editor {
        root = root.child(editor);
    }
    root
}

pub(super) fn ceiling_caption(state: MasterCeiling, gain: f32) -> (String, String, bool) {
    let (face, reason) = match state {
        MasterCeiling::Absent => ("After FX", "No master limiter"),
        MasterCeiling::Bypassed => ("Limiter off", "Master limiter bypassed"),
        MasterCeiling::FollowedByFx => ("FX after limit", "Enabled inserts follow the limiter"),
        MasterCeiling::Unavailable => ("Limit unknown", "Limiter unavailable"),
        MasterCeiling::Variable => ("Limit varies", "Limiter ceiling is automated or modulated"),
        MasterCeiling::Fixed(_) if gain <= rizz_engine::VOLUME_FLOOR_DB => {
            ("Fader silent", "Master gain at the silence floor")
        }
        MasterCeiling::Fixed(db) => {
            let predicted = db + gain;
            let warning = predicted > 0.;
            let advice = if warning {
                " · lower the master fader to avoid clipping"
            } else {
                ""
            };
            return (
                format!("Est {predicted:+.2} dB"),
                format!(
                    "Final limiter {db:.2} dB, master {gain:+.2} dB. Estimated ceiling {predicted:+.2} dBFS before clamp{advice}. See the meter for actual peaks."
                ),
                warning,
            );
        }
    };
    (
        face.into(),
        format!("{reason}. Master gain follows all inserts. Check the output meter for clipping."),
        false,
    )
}

fn master_width(strip_w: f32, mode: WidthMode) -> f32 {
    let extra = if mode == WidthMode::Narrow {
        34.0
    } else {
        44.0
    };
    // Wide projects benefit from adaptive channels, but the output bus only
    // needs enough extra room for its status text. Cap its growth instead of
    // turning the pinned strip into a decorative side panel.
    strip_w.min(156.0) + extra
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::engine_api::{MeterFrame, MeterTarget};
    use rune::{Env, GesturePhase, Key, KeyEvent, Runtime, WheelEvent};
    use std::{path::Path, sync::Arc};

    fn test_view(s: &Studio, _: &mut rune::Cx<Studio>) -> El {
        view(s, 1100.0, 430.0)
    }

    thread_local! {
        static COMPACT_PANEL_H: std::cell::Cell<f32> = const { std::cell::Cell::new(220.0) };
    }

    fn studio_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = super::super::score::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            test_view,
            (1100.0, 430.0),
            Env::new(true, 1.),
        ))
    }

    #[test]
    fn master_ceiling_tracks_insert_order_automation_and_fader_without_writes() -> anyhow::Result<()>
    {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        use rizz_engine::automation::{Point, Shape};
        let mut rt = studio_runtime()?;
        let target = DeviceTarget::Master;
        let ctl = &mut rt.state.song.ctl;
        assert_eq!(ctl.master_ceiling(), MasterCeiling::Absent);
        let end = ctl.project().master().devices().len();
        let id = ctl.insert_builtin(target, end, BuiltinKind::Limiter)?;
        ctl.set_master_volume(6.)?;
        assert_eq!(ctl.master_ceiling(), MasterCeiling::Fixed(-1.));
        let revision = ctl.document_revision();
        rt.frame(0.);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("mix-master-ceiling")
                    && e.text.as_deref() == Some("Est +5.00 dB"))
        );
        let ctl = &mut rt.state.song.ctl;
        assert_eq!(ctl.document_revision(), revision);
        assert!(ceiling_caption(ctl.master_ceiling(), 6.).2);
        assert!(!ceiling_caption(ctl.master_ceiling(), 1.).2);
        ctl.set_builtin_param(target, id, "ceiling_db", -8.)?;
        let (caption, _, warning) = ceiling_caption(ctl.master_ceiling(), 6.);
        assert_eq!(caption, "Est -2.00 dB");
        assert!(!warning);
        let later = ctl.insert_builtin(target, end + 1, BuiltinKind::Delay)?;
        assert_eq!(ctl.master_ceiling(), MasterCeiling::FollowedByFx);
        ctl.set_builtin_enabled(target, later, false)?;
        assert_eq!(ctl.master_ceiling(), MasterCeiling::Fixed(-8.));
        ctl.set_builtin_enabled(target, id, false)?;
        assert_eq!(ctl.master_ceiling(), MasterCeiling::Bypassed);
        ctl.set_builtin_enabled(target, id, true)?;
        ctl.edit_automation(
            target,
            id,
            "ceiling_db",
            None,
            Some(Point {
                tick: 480,
                value: -3.,
                shape: Shape::Linear,
            }),
        )?;
        assert_eq!(ctl.master_ceiling(), MasterCeiling::Variable);
        assert!(ctl.undo()?);
        assert_eq!(ctl.master_ceiling(), MasterCeiling::Fixed(-8.));
        Ok(())
    }

    fn wait_for_track_meter(
        song: &mut super::super::score::Score,
        track: TrackId,
        operation: &str,
    ) -> anyhow::Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if song.ctl.telemetry().tracks.contains_key(&track) {
                return Ok(());
            }
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "null engine did not install {operation}"
            );
            std::thread::yield_now();
        }
    }

    fn routing_runtime(
        send_count: usize,
    ) -> anyhow::Result<(Runtime<Studio>, TrackId, Vec<TrackId>)> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        routing_runtime_at(&path, send_count, (1100., 430.))
    }

    fn routing_runtime_at(
        path: &Path,
        send_count: usize,
        size: (f32, f32),
    ) -> anyhow::Result<(Runtime<Studio>, TrackId, Vec<TrackId>)> {
        use rizzdaw_rune::mixer::ReturnKind;
        let mut song = super::super::score::Score::load(path, true)?;
        let source = song.doc().tracks()[0].id();
        let mut returns = Vec::new();
        for return_index in 0..=send_count {
            let track = song.ctl.add_return(ReturnKind::Empty)?;
            wait_for_track_meter(&mut song, track, &format!("fixture return {return_index}"))?;
            returns.push(track);
        }
        for (index, target) in returns.iter().enumerate().take(send_count) {
            let strips = song.ctl.mixer_strips();
            let owner = strips
                .iter()
                .find(|strip| strip.track == source)
                .expect("source projection");
            let intent = owner
                .intent(Action::Send {
                    index,
                    value: Some(SendSlot {
                        target: *target,
                        db: -12.0,
                        pre: false,
                    }),
                })
                .expect("fixture send intent");
            song.ctl.apply_mixer_intent(intent)?;
        }
        Ok((
            Runtime::new(
                Studio::new(song),
                |s, cx: &mut rune::Cx<Studio>| {
                    let (w, h) = cx.window_size();
                    view(s, w, h)
                },
                size,
                Env::new(true, 1.),
            ),
            source,
            returns,
        ))
    }

    fn grouped_runtime() -> anyhow::Result<(Runtime<Studio>, [TrackId; 4], TrackId, TrackId)> {
        use rizzdaw_rune::mixer::ReturnKind;
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut song = super::super::score::Score::load(&path, true)?;
        let originals: [TrackId; 4] = song.doc().tracks()[..4]
            .iter()
            .map(|track| track.id())
            .collect::<Vec<_>>()
            .try_into()
            .expect("afterglow has four tracks");
        let group = song.ctl.add_return(ReturnKind::Group)?;
        let empty = song.ctl.add_return(ReturnKind::Empty)?;
        song.ctl.set_mix_output(originals[0], Some(group))?;
        song.ctl.set_mix_output(originals[1], Some(group))?;
        Ok((
            Runtime::new(
                Studio::new(song),
                test_view,
                (1100.0, 430.0),
                Env::new(true, 1.),
            ),
            originals,
            group,
            empty,
        ))
    }

    fn key(rt: &mut Runtime<Studio>, key: Key) {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn focused_key(rt: &Runtime<Studio>) -> Option<String> {
        rt.elements()
            .into_iter()
            .find(|element| element.focused)
            .and_then(|element| element.key)
    }

    fn item_selected(rt: &Runtime<Studio>, key: &str) -> bool {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .is_some_and(|element| element.item_selected)
    }

    fn accessibility_node<'a>(
        node: &'a serde_json::Value,
        key: &str,
    ) -> Option<&'a serde_json::Value> {
        if node.get("key").and_then(|key_value| key_value.as_str()) == Some(key) {
            return Some(node);
        }
        node.get("children")
            .and_then(|children| children.as_array())
            .into_iter()
            .flatten()
            .find_map(|child| accessibility_node(child, key))
    }

    pub(super) fn bank_active_descendant(rt: &Runtime<Studio>) -> Option<String> {
        let tree = rt.accessibility_json();
        accessibility_node(&tree, "mix-bank")
            .and_then(|bank| bank.get("activeDescendant"))
            .and_then(|active| active.as_str())
            .map(str::to_owned)
    }

    fn master_overload() -> Telemetry {
        Telemetry {
            master: Some(MeterFrame {
                target: MeterTarget::Master,
                peak_l: 1.2,
                peak_r: 0.5,
                rms_l: 0.2,
                rms_r: 0.1,
            }),
            ..Telemetry::default()
        }
    }

    #[cfg(feature = "workspace-experimental")]
    fn detail_text(rt: &Runtime<Studio>, id: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(id))
            .and_then(|e| e.text)
            .unwrap_or_else(|| panic!("missing detail field {id}"))
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn ux11_wide_channel_holds_require_a_complete_stereo_measurement() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        let key = format!("mix-peak-value-{id}");
        let mut frame = master_overload();
        frame.tracks.insert(
            id,
            MeterFrame {
                target: MeterTarget::Track(id),
                ..frame.master.unwrap()
            },
        );
        rt.state.frame = Some(frame);
        rt.frame(0.);
        assert_eq!(detail_text(&rt, &key), "L+1.6 R-6.0");
        assert_eq!(detail_text(&rt, &format!("mix-peak-status-{id}")), "CLIP L");
        for (right, expected) in [(f32::NAN, "—"), (0., "L+1.6 R-6.0")] {
            rt.update(|s, _| {
                let f = s.frame.as_mut().unwrap();
                f.meter_serial += 1;
                let track = f.tracks.get_mut(&id).unwrap();
                track.peak_l = 0.;
                track.peak_r = right;
            });
            rt.frame(0.016);
            assert_eq!(detail_text(&rt, &key), expected);
        }
        rt.click(&format!("mix-peak-{id}"));
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, &key), "L≤−60 R≤−60");
        assert_eq!(detail_text(&rt, "mix-peak-status-master"), "CLIP L");
        rt.update(|s, _| s.lost = true);
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, &key), "—");
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn ux11_stereo_hold_identifies_overload_and_hides_incomplete_drains() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let doc = rt.state.song.doc().clone();
        rt.state.frame = Some(master_overload());
        rt.frame(0.);
        assert_eq!(detail_text(&rt, "mix-master-hold-L"), "+1.6");
        assert_eq!(detail_text(&rt, "mix-master-hold-R"), "-6.0");
        assert_eq!(detail_text(&rt, "mix-master-rms-L"), "-14.0");
        assert_eq!(detail_text(&rt, "mix-master-rms-R"), "-20.0");
        assert_eq!(detail_text(&rt, "mix-peak-status-master"), "CLIP L");
        assert_eq!(detail_text(&rt, "mix-master-device-clips"), "0");

        let mut sample = master_overload().master.unwrap();
        sample.peak_r = f32::NAN;
        for missing in [None, Some(sample)] {
            rt.update(|s, _| {
                let f = s.frame.as_mut().unwrap();
                f.meter_serial += 1;
                f.master = missing;
            });
            rt.frame(0.016);
            assert_eq!(detail_text(&rt, "mix-master-meter-empty"), "No meter data");
            assert_eq!(detail_text(&rt, "mix-peak-value-master"), "—");
            assert!(rt.find("mix-master-hold-L").is_none());
        }
        rt.update(|s, _| {
            let f = s.frame.as_mut().unwrap();
            f.meter_serial += 1;
            f.master = Some(MeterFrame {
                peak_l: 1.,
                peak_r: 1.25,
                rms_l: -1.,
                ..sample
            });
        });
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-master-rms-L"), "n/a");
        assert_eq!(detail_text(&rt, "mix-peak-status-master"), "CLIP LR");
        rt.click("mix-peak-master");
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-peak-status-master"), "CLIP R");
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn ux11_insert_chain_and_master_output_fit_review_sizes() -> anyhow::Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        let (mut rt, _, buses) = routing_runtime(0)?;
        let bus = buses[0];
        let target = DeviceTarget::Track(bus);
        let ctl = &mut rt.state.song.ctl;
        ctl.insert_builtin(target, 0, BuiltinKind::Saturation)?;
        let comp = ctl.insert_builtin(target, 1, BuiltinKind::Compressor)?;
        ctl.insert_builtin(target, 2, BuiltinKind::Filter)?;
        rt.state.mix.cursor = Some(MixerStrip::Track(bus));
        let full = "3 FX · Saturation → Compressor → Filter";
        for (size, caption, output) in [
            ((1024., 425.), "3 FX · Sat → Comp → Filter", "Output off"),
            ((1440., 749.), full, "Stereo · Output off"),
        ] {
            rt.set_viewport(size, 1.);
            rt.frame(0.016);
            assert_eq!(detail_text(&rt, "mix-master-output"), output);
            assert_eq!(detail_text(&rt, "mix-insert-chain"), caption);
            let button = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("mix-add-insert"))
                .unwrap();
            assert!(button.label.unwrap().ends_with(full));
            assert!(button.help.unwrap().ends_with(full));
        }
        let ctl = &mut rt.state.song.ctl;
        ctl.set_builtin_enabled(target, comp, false)?;
        ctl.insert_builtin(target, 3, BuiltinKind::Delay)?;
        rt.set_viewport((1024., 220.), 1.);
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-insert-chain"), "4 FX · 3 active");
        assert_eq!(detail_text(&rt, "mix-master-output"), "Output off");
        rt.update(|s, _| s.lost = true);
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-master-output"), "Stereo · Offline");
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn ux11_route_and_insert_rows_fit_short_and_tall_consoles() -> anyhow::Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        let (mut rt, source, buses) = routing_runtime(1)?;
        let bus = buses[0];
        let target = DeviceTarget::Track(bus);
        let ctl = &mut rt.state.song.ctl;
        let filter = ctl.insert_builtin(target, 0, BuiltinKind::Filter)?;
        ctl.insert_builtin(target, 1, BuiltinKind::Delay)?;
        ctl.set_builtin_enabled(target, filter, false)?;
        let depth = ctl.undo_stack().undo_len();
        rt.state.mix.cursor = Some(MixerStrip::Track(bus));
        // Mixer client heights from the 1024×576 and 1440×900 layouts.
        for (w, h) in [(1024., 425.), (1440., 749.)] {
            rt.set_viewport((w, h), 1.);
            rt.frame(0.016);
            assert_eq!(
                detail_text(&rt, "mix-insert-chain"),
                "2 FX · Filter (off) → Delay"
            );
            let scene = rt.elements();
            let rect = |key: &str| {
                scene
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .rect
            };
            let mut right = 0.;
            for key in [
                "mix-route-open",
                "mix-add-insert",
                "mix-point-open",
                "mix-detail-toggle",
                "mix-nav-open",
                "mix-add-return",
            ] {
                let [x, y, width, height] = rect(key);
                assert!(
                    x >= right && y >= 0. && y + height <= rect("mix-bank")[1],
                    "{key}"
                );
                right = x + width;
            }
            let send = rect(&send_target_key(source, 0));
            let duck = rect(&duck_row_key(source));
            let volume = rect(&format!("mix-volume-{source}"));
            let master = rect("mix-volume-master");
            let bridge = rect("mix-master-bridge");
            let readout = rect(&format!("mix-readout-volume-{source}"));
            let strip = rect("mix-strip-master");
            let bank = rect("mix-bank");
            assert_eq!(strip[0] + strip[2], bank[0] + bank[2]);
            // Leave room for the grip at both endpoints and L/R below the meter.
            assert!(duck[1] + duck[3] + 10. <= volume[1]);
            assert!(bridge[1] + bridge[3] + 11. <= master[1]);
            assert!(volume[1] + volume[3] + 13. <= readout[1]);
            assert_eq!((volume[1], volume[3]), (master[1], master[3]));
            assert!(master[3] >= if w == 1024. { 100. } else { 330. });
            if w == 1440. {
                let output = rect(&format!("mix-output-{source}"));
                assert!(output[1] + output[3] <= send[1]);
                assert_eq!(send[3], 24.);
            }
        }
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn meter_detail_follows_roving_return_and_master_without_filling_missing_data()
    -> anyhow::Result<()> {
        let (mut rt, _, _, bus) = grouped_runtime()?;
        let mut f = master_overload();
        f.tracks.insert(
            bus,
            MeterFrame {
                target: MeterTarget::Track(bus),
                peak_l: 0.5,
                peak_r: 0.,
                rms_l: 0.0001,
                rms_r: f32::NAN,
            },
        );
        rt.state.frame = Some(f);
        rt.frame(0.);
        assert!(rt.find("mix-detail").is_none());
        rt.click("mix-detail-toggle");
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-detail-peak-L"), "Peak no reading");
        assert!(rt.find("mix-detail-reset").is_none());
        key(&mut rt, Key::End);
        assert_eq!(detail_text(&rt, "mix-detail-name"), "Master");
        assert_eq!(detail_text(&rt, "mix-detail-peak-L"), "Peak +1.6 dBFS");
        assert_eq!(detail_text(&rt, "mix-detail-gr"), "GR no reading");
        key(&mut rt, Key::Left);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(bus)));
        assert_eq!(detail_text(&rt, "mix-detail-peak-L"), "Peak -6.0 dBFS");
        assert_eq!(detail_text(&rt, "mix-detail-peak-R"), "Peak -inf dBFS");
        assert_eq!(detail_text(&rt, "mix-detail-rms-L"), "RMS -80.0 dBFS");
        assert_eq!(detail_text(&rt, "mix-detail-rms-R"), "RMS no reading");
        assert_eq!(detail_text(&rt, "mix-detail-hold-R"), "Hold ≤-60 dBFS");
        rt.update(|s, _| {
            let f = s.frame.as_mut().unwrap();
            f.meter_serial += 1;
            f.tracks.clear();
        });
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-detail-hold-L"), "Hold no reading");
        assert!(rt.find("mix-detail-reset").is_none());
        rt.update(|s, _| s.lost = true);
        rt.frame(0.016);
        assert!(rt.find("mix-detail-loss").is_some());
        assert!(rt.find("mix-detail-peak-L").is_none());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn meter_detail_reset_rebases_only_the_active_stereo_latch() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let doc = rt.state.song.doc().clone();
        let id = doc.tracks()[0].id();
        let mut f = master_overload();
        f.tracks.insert(
            id,
            MeterFrame {
                target: MeterTarget::Track(id),
                ..f.master.unwrap()
            },
        );
        rt.state.frame = Some(f);
        rt.state.mix.cursor = Some(MixerStrip::Master);
        rt.frame(0.);
        rt.click("mix-detail-toggle");
        rt.frame(0.016);
        rt.click("mix-detail-reset");
        rt.frame(0.016);
        assert!(rt.state.mix.meters.borrow().buses[&None].clipped());
        rt.update(|s, _| {
            let f = s.frame.as_mut().unwrap();
            f.meter_serial += 1;
            f.master = Some(MeterFrame {
                target: MeterTarget::Master,
                peak_l: 0.25,
                peak_r: 0.,
                rms_l: 0.125,
                rms_r: 0.,
            });
        });
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-detail-hold-L"), "Hold +1.6 dBFS");
        assert_eq!(detail_text(&rt, "mix-detail-peak-L"), "Peak -12.0 dBFS");
        rt.click("mix-detail-reset");
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-detail-hold-L"), "Hold -12.0 dBFS");
        assert_eq!(detail_text(&rt, "mix-detail-rms-L"), "RMS -18.1 dBFS");
        assert!(!rt.state.mix.meters.borrow().buses[&None].clipped());
        assert!(rt.state.mix.meters.borrow().buses[&Some(id)].clipped());
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn meter_detail_compact_header_preserves_bank_and_pinned_geometry() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = super::super::score::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut rune::Cx<Studio>| view(s, 680., 180.),
            (680., 180.),
            Env::new(true, 1.),
        );
        let rect = |rt: &Runtime<Studio>, id: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(id))
                .unwrap()
                .rect
        };
        rt.state.frame = Some(master_overload());
        rt.frame(0.);
        let bank = rect(&rt, "mix-bank");
        let master = rect(&rt, "mix-strip-master");
        let id = rt.state.song.doc().tracks()[0].id();
        rt.click(&format!("mix-select-{id}"));
        rt.frame(0.016);
        key(&mut rt, Key::Text("d".into()));
        assert_eq!(bank, rect(&rt, "mix-bank"));
        assert_eq!(master, rect(&rt, "mix-strip-master"));
        let mut right = 0.;
        for id in [
            "mix-detail",
            "mix-detail-toggle",
            "mix-nav-open",
            "mix-add-return",
        ] {
            let [x, y, w, h] = rect(&rt, id);
            assert!(x >= right && y >= 0. && y + h <= bank[1] && x + w <= 680.);
            right = x + w;
        }
        assert!(rt.find("mix-detail-rms-R").is_some());
        assert!(rt.find("mix-detail-hold-R").is_none());
        assert!(rt.find("mix-detail-reset").is_none());
        key(&mut rt, Key::Text("d".into()));
        assert!(rt.find("mix-detail").is_none());
        Ok(())
    }

    #[test]
    fn measurements_flow_while_stopped_and_repeat_serials_are_ignored() {
        let mut meters = Meters::default();
        // The transport never plays in this test: live monitor measurement
        // must still reach the bus, because the engine measures regardless.
        let mut f = master_overload();
        meters.update(Some(&f));
        assert!(
            meters.buses[&None].clipped(),
            "stopped transport never blocks measured over-range"
        );
        assert!(meters.buses[&None].peak_db[0] > -60.);
        // A redraw of the same measurement batch is not a new measurement.
        meters.buses.remove(&None);
        meters.update(Some(&f));
        assert!(
            meters.buses.is_empty(),
            "repeat serial must not resurrect the cleared bus"
        );
        // The next batch is fresh even though the position never advanced.
        f.meter_serial += 1;
        meters.update(Some(&f));
        assert!(meters.buses.contains_key(&None));
        let before = meters.buses[&None].hold_db()[0];
        assert!(before > -60., "peak hold latched without playback");
        // Reset while the over-range measurement is current truthfully keeps
        // the latch; once the measured input itself is clean, the same reset
        // clears it. Silence never releases the hold on its own.
        meters.buses.get_mut(&None).unwrap().reset();
        assert!(
            meters.buses[&None].clipped(),
            "reset during an ongoing over-range measurement stays truthful"
        );
        f.meter_serial += 1;
        f.master = Some(MeterFrame {
            target: MeterTarget::Master,
            peak_l: 0.,
            peak_r: 0.,
            rms_l: 0.,
            rms_r: 0.,
        });
        meters.update(Some(&f));
        assert!(
            meters.buses[&None].clipped(),
            "the latch is sticky through measured silence"
        );
        assert_eq!(
            meters.buses[&None].hold_db()[0],
            before,
            "held peak never decays"
        );
        meters.buses.get_mut(&None).unwrap().reset();
        assert!(
            !meters.buses[&None].clipped(),
            "reset in measured silence clears the latch"
        );
    }

    #[test]
    fn unavailable_measurement_is_identified_on_the_peak_row() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        // Require a rendered measurement before loss. An unchanged first
        // frame already says unavailable and would make this test vacuous.
        rt.update(|s, _| s.frame = Some(master_overload()));
        rt.frame(0.016);
        let before = rt.accessibility_json();
        assert!(
            accessibility_node(&before, "mix-peak-master").unwrap()["name"]
                .as_str()
                .unwrap()
                .contains("dBFS")
        );
        // Device loss: no telemetry reaches the strips at all.
        rt.update(|s, _| {
            s.lost = true;
            s.frame = None;
        });
        rt.frame(0.016);
        let tree = rt.accessibility_json();
        let node = accessibility_node(&tree, "mix-peak-master").expect("master peak row mounted");
        let label = node["name"].as_str().unwrap_or_default();
        assert!(
            label.contains("measurement unavailable"),
            "unavailable measurement must be identified, not shown as silence: {label}"
        );
        assert!(
            !label.contains("dBFS"),
            "no stale held peak survives as current evidence: {label}"
        );
        Ok(())
    }

    #[test]
    fn device_loss_marks_buses_unavailable_instead_of_showing_stale_levels() {
        let mut meters = Meters::default();
        let mut f = master_overload();
        meters.update(Some(&f));
        assert!(meters.buses[&None].available());
        assert!(meters.buses[&None].clipped());
        f.meter_serial += 1;
        f.device_lost = true;
        meters.update(Some(&f));
        let meter = &meters.buses[&None];
        assert!(
            !meter.available(),
            "loss is identified, not displayed as zero"
        );
        assert!(
            !meter.clipped(),
            "no stale latch survives as current evidence"
        );
        assert_eq!(meter.hold_db(), [-60.; 2]);
        assert_eq!(meter.peak_db, [-60.; 2]);
        // Recovery: fresh measurements repopulate availability on their own.
        f.device_lost = false;
        f.meter_serial += 1;
        meters.update(Some(&f));
        assert!(meters.buses[&None].available());
    }

    #[test]
    fn fader_and_meter_maps_have_correct_endpoints_and_detents() {
        assert_eq!(fader_position(6.0), 1.0);
        assert_eq!(fader_position(f32::NEG_INFINITY), 0.0);
        assert_eq!(fader_y(6.0, 100.0, 200.0), 100.0);
        assert_eq!(fader_y(f32::NEG_INFINITY, 100.0, 200.0), 300.0);
        let unity = fader_position(0.0);
        assert!(
            unity > 0.8 && unity < 0.9,
            "unity keeps fine travel: {unity}"
        );
        assert!(fader_position(-24.0) < fader_position(-12.0));
        assert_eq!(meter_y(6.0, 10.0, 330.0), 10.0);
        assert_eq!(meter_y(-60.0, 10.0, 330.0), 340.0);
        assert!((meter_y(0.0, 10.0, 330.0) - (10.0 + 330.0 / 11.0)).abs() < 0.001);
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn bank_reuses_routing_across_meter_frames_but_invalidates_on_edits_and_folds()
    -> anyhow::Result<()> {
        let (mut rt, originals, group, _) = grouped_runtime()?;
        rt.frame(0.0);
        let original = bank::Projection::for_view(&rt.state);
        assert_eq!(original.route(originals[0]).unwrap().output, Some(group));
        // This headless runtime has no Studio poll. Direct state writes do
        // not invalidate Rune's retained view; deliver a real update turn.
        rt.update(|s, _| s.frame = Some(master_overload()));
        rt.frame(0.016);
        assert!(rt.state.mix.meters.borrow().buses[&None].clipped());
        assert!(Arc::ptr_eq(
            &original,
            &bank::Projection::for_view(&rt.state)
        ));
        let tree = rt.accessibility_json();
        let label = accessibility_node(&tree, "mix-peak-master").unwrap()["name"]
            .as_str()
            .unwrap();
        assert!(
            label.contains("+1.6 dBFS") && label.contains("clipping held"),
            "{label}"
        );

        rt.state.mix.folded_groups.insert(group);
        let folded = bank::Projection::for_view(&rt.state);
        assert!(!folded.order.contains(&MixerStrip::Track(originals[0])));
        rt.state.song.ctl.set_mix_output(originals[0], None)?;
        let edited = bank::Projection::for_view(&rt.state);
        assert_eq!(edited.route(originals[0]).unwrap().output, None);
        assert!(edited.order.contains(&MixerStrip::Track(originals[0])));
        assert!(rt.state.song.ctl.undo()?);
        let restored = bank::Projection::for_view(&rt.state);
        assert_eq!(restored.order, folded.order);
        assert_ne!(
            restored.route(group).unwrap().revision,
            folded.route(group).unwrap().revision
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn channels_returns_and_master_share_travel_when_send_rows_expand() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(4)?;
        for expanded in [false, true] {
            if expanded {
                rt.click(&format!("mix-send-expander-{source}"));
            }
            rt.frame(0.016);
            let elements = rt.elements();
            let travel = |key: &str| {
                let rect = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .rect;
                (rect[1], rect[3])
            };
            let master = travel("mix-volume-master");
            assert!(master.1 >= 100.0);
            for id in [source, returns[0]] {
                assert_eq!(travel(&format!("mix-volume-{id}")), master);
            }
            let bank = bank::Projection::for_view(&rt.state);
            assert_eq!(bank.row_count(620.0), if expanded { 12 } else { 10 });
            assert_eq!(bank.row_count(178.0), 6);
        }
        Ok(())
    }

    #[test]
    fn width_modes_and_geometry_keep_hit_targets_and_text_budgets() {
        assert_eq!(width_mode(1100.0), WidthMode::Narrow);
        assert_eq!(width_mode(1440.0), WidthMode::Standard);
        assert_eq!(width_mode(1920.0), WidthMode::Expanded);
        for width in [104.0, 128.0, 156.0, 200.0] {
            let g = Geometry::new(width, 620.0, false);
            assert!(g.button_w >= 24.0);
            assert!(g.meter_label_x < width + 8.0);
            assert_eq!(g.name_width(false), width - 18.);
            assert_eq!(g.name_width(true), width - 48.);
            assert!(g.travel() > 300.0);
            assert!(g.fader_x > 30.0 && g.fader_x < width - 35.0);
        }
        assert_eq!(strip_width(WidthMode::Narrow, 1100.0, 9, 16.0), 104.0);
        assert_eq!(strip_width(WidthMode::Standard, 1440.0, 9, 16.0), 128.0);
        let expanded = strip_width(WidthMode::Expanded, 1920.0, 9, 16.0);
        assert!(expanded > 175.0 && expanded <= 184.0);
        assert_eq!(strip_width(WidthMode::Expanded, 1920.0, 128, 16.0), 156.0);
        assert_eq!(master_width(104.0, WidthMode::Narrow), 138.0);
        assert_eq!(master_width(128.0, WidthMode::Standard), 172.0);
        assert_eq!(master_width(184.0, WidthMode::Expanded), 200.0);
    }

    #[test]
    fn mounted_pad_fader_updates_its_arrangement_header_through_save() -> anyhow::Result<()> {
        use crate::{Controller, Score, layout::BottomTab};
        use rizzdaw_rune::controller::routing::MixAutomationLane;

        let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&root.path().join("Song.rizz"))?;
        let mut ctl = Controller::open(&path, true)?;
        let other = ctl.project().tracks()[0].id();
        let pad = ctl.add_forge_track("Gold Finch")?;
        ctl.rename_track(pad, "Pad")?;
        // Northbound's Pad starts at -6 dB with no volume lane. Give the
        // adjacent track the same base and a separate +3 dB mix offset.
        for id in [other, pad] {
            ctl.set_volume(id, -6.)?;
        }
        ctl.edit_mix_automation(
            other,
            MixAutomationLane::Volume,
            None,
            Some(rizz_engine::mix::Point { tick: 0, value: 3. }),
        )?;
        let saved = root.path().join("Northbound.rizz");
        ctl.save_as(&saved)?;
        drop(ctl);
        let mount = || -> anyhow::Result<Runtime<Studio>> {
            let mut s = Studio::new(Score::load(&saved, true)?);
            s.layout.bottom_open = true;
            s.layout.bottom_tab = BottomTab::Mixer;
            s.layout.set_bottom_tab_height(BottomTab::Mixer, 440.);
            let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
            rt.frame(0.);
            rt.settle_all();
            Ok(rt)
        };
        let check = |rt: &Runtime<Studio>, header: &str, mixer: &str| {
            // Read the mounted text inside each ID's own rectangle, not
            // the slider's accessibility value or a matching scale tick.
            let scene = rt.elements();
            let check_text = |key: String, expected: &str| {
                let [x, y, w, h] = scene
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
                    .unwrap_or_else(|| panic!("missing {key}"))
                    .rect;
                let readings: Vec<_> = scene
                    .iter()
                    .filter(|e| {
                        let [left, top, width, height] = e.rect;
                        !e.exiting
                            && width > 0.
                            && height > 0.
                            && (x..x + w).contains(&(left + width / 2.))
                            && (y..y + h).contains(&(top + height / 2.))
                    })
                    .filter_map(|e| e.text.as_deref())
                    .filter(|t| t.ends_with(" dB"))
                    .collect();
                assert_eq!(readings, [expected], "{key}");
            };
            check_text(format!("track-{pad}"), header);
            check_text(format!("mix-readout-volume-{pad}"), mixer);
            check_text(format!("track-{other}"), "-6.0 dB");
            let doc = rt.state.song.doc();
            assert_eq!(doc.track(pad).unwrap().name(), "Pad");
            assert!(
                v2::Patch::read(doc.track(pad).unwrap())
                    .unwrap()
                    .volume
                    .is_empty()
            );
            let sibling = doc.track(other).unwrap();
            assert_eq!(sibling.volume_db().get(), -6.);
            assert_eq!(v2::Patch::read(sibling).unwrap().volume[0].value, 3.);
        };
        let mut rt = mount()?;
        check(&rt, "-6.0 dB", "-6.00 dB");
        let key = format!("mix-volume-{pad}");
        let [x, y, w, h] = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .unwrap()
            .rect;
        let (x, y) = (x + w / 2., y + h / 2.);
        // Down 20.343% of fader travel lands on the reported -17.77 dB.
        let end = y + h * 0.20343;
        rt.pointer_down(x, y);
        rt.pointer_move(x, end);
        rt.frame(0.016);
        rt.pointer_up(x, end);
        rt.frame(0.016);
        let db = rt.state.song.doc().track(pad).unwrap().volume_db();
        assert!((db.get() + 17.77).abs() < 0.005, "{}", db.get());
        check(&rt, "-17.8 dB", "-17.77 dB");
        assert!(rt.state.target.is_some() && rt.state.song.ctl.undo_stack().is_dirty());
        rt.update(|s, tx| s.save_current(tx));
        crate::session::settle_save(&mut rt);
        rt.frame(0.016);
        assert!(
            !rt.state.song.ctl.undo_stack().is_dirty(),
            "{}",
            rt.state.notice
        );
        check(&rt, "-17.8 dB", "-17.77 dB");
        drop(rt);
        let reopened = mount()?;
        assert_eq!(
            reopened.state.song.doc().track(pad).unwrap().volume_db(),
            db
        );
        check(&reopened, "-17.8 dB", "-17.77 dB");
        Ok(())
    }

    #[test]
    fn exact_entry_validates_then_commits_one_edit() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[1].id();
        let before = rt.state.song.doc().tracks()[1].volume_db().get();
        rt.frame(0.0);
        rt.click(&format!("mix-readout-volume-{id}"));
        rt.frame(0.016);
        assert!(rt.state.mix.entry.as_ref().is_some_and(|entry| {
            entry.target == Target::Volume(Some(id)) && entry.error.is_none()
        }));

        rt.paste("loud");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.song.doc().tracks()[1].volume_db().get(), before);
        assert!(
            rt.state
                .mix
                .entry
                .as_ref()
                .is_some_and(|entry| { entry.error == Some(EntryError::Invalid) })
        );

        key(&mut rt, Key::Command('a'));
        rt.paste("-3.5 dB");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.entry.is_none());
        assert_eq!(rt.state.song.doc().tracks()[1].volume_db().get(), -3.5);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(rt.state.song.doc().tracks()[1].volume_db().get(), before);
        assert!(!rt.state.song.ctl.undo()?);
        Ok(())
    }

    #[test]
    fn exact_entry_escape_discards_the_draft_without_an_edit() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[1].id();
        let before = rt.state.song.doc().clone();
        rt.frame(0.0);
        rt.click(&format!("mix-readout-volume-{id}"));
        rt.frame(0.016);
        rt.paste("-20 dB");
        rt.frame(0.016);
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.entry.is_none());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        Ok(())
    }

    // Ten strips in a 500-wide console: the channel bank scrolls for real and
    // the virtualization overscan cannot keep every strip mounted.
    fn narrow_scroll_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut song = super::super::score::Score::load(&path, true)?;
        for extra in 0..6 {
            song.ctl.add_track(&format!("Overflow {extra}"))?;
        }
        Ok(Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut rune::Cx<Studio>| view(s, 500.0, 430.0),
            (500.0, 430.0),
            Env::new(true, 1.),
        ))
    }

    fn scroll_channel_bank(rt: &mut Runtime<Studio>, dx: f32) {
        let Some((x, y)) = rt.find("mix-channel-scroll") else {
            return;
        };
        rt.wheel_xy(x + 120.0, y + 120.0, dx, 0.0);
        rt.frame(0.016);
    }

    fn scroll_strip_out(rt: &mut Runtime<Studio>, key: &str) {
        for _ in 0..40 {
            if rt.find(key).is_none() {
                return;
            }
            scroll_channel_bank(rt, -220.0);
        }
    }

    #[test]
    fn mixer_inactive_rail_passes_wheel_to_the_overflowing_bank() -> anyhow::Result<()> {
        let mut rt = narrow_scroll_runtime()?;
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        let id = before.tracks()[1].id();
        let key = format!("mix-volume-{id}");
        rt.click("mix-volume-master");
        rt.frame(0.016);
        let master = rt.find("mix-volume-master");
        let (x, y) = rt.find(&key).unwrap();
        rt.wheel_event(WheelEvent::new(0., -60.).at(x, y));
        rt.frame(0.016);
        assert!(rt.find(&key).unwrap().0 < x);
        assert_eq!(rt.find("mix-volume-master"), master);
        assert!(rt.state.mix.wheel_owner.is_none());
        assert!(!input_control(&rt.state, Target::Volume(Some(id))).active());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn capture_owns_pan_text_while_entry_waits_for_focus() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.update(|s, tx| open_entry(s, Target::Pan(id), "0".into(), tx));
        assert!(rt.state.mix.entry.is_some());
        let mut capture_tx = rune::Tx::default();
        for event in [
            KeyEvent::from(Key::Text("2".into())),
            KeyEvent::from(Key::Text("5".into())),
            KeyEvent {
                key: Key::Text("R".into()),
                mods: rune::Mods::SHIFT,
            },
        ] {
            assert!(capture_entry_key(&mut rt.state, &event, &mut capture_tx));
        }
        assert_eq!(
            rt.state
                .mix
                .entry
                .as_ref()
                .map(|entry| entry.edit.text.as_str()),
            Some("25R")
        );
        assert!(rt.state.mix.popup.is_none());
        assert!(capture_entry_key(
            &mut rt.state,
            &KeyEvent::from(Key::Enter),
            &mut capture_tx
        ));
        assert!(rt.state.mix.entry.is_none());
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn routing_exact_entry_refuses_to_replace_a_live_send_session() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let send = RoutingTarget::SendLevel { track, index: 0 };
        rt.update(|s, tx| open_routing_entry(s, send, "-12".into(), tx));
        assert!(rt.state.mix.send_entry.ui.active);
        rt.update(|s, tx| open_routing_entry(s, RoutingTarget::DuckAmount(track), "0".into(), tx));
        assert_eq!(
            rt.state
                .mix
                .routing_entry
                .as_ref()
                .map(|entry| entry.target.key()),
            Some(send.key())
        );
        assert!(rt.state.mix.send_entry.ui.active);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn capture_owns_send_text_while_entry_waits_for_focus() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        rt.update(|s, tx| open_routing_entry(s, target, "-12".into(), tx));
        assert!(rt.state.mix.routing_entry.is_some());
        let mut capture_tx = rune::Tx::default();
        for event in [
            KeyEvent::from(Key::Text("-".into())),
            KeyEvent::from(Key::Text("3".into())),
        ] {
            assert!(capture_entry_key(&mut rt.state, &event, &mut capture_tx));
        }
        assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-3");
        assert!(capture_entry_key(
            &mut rt.state,
            &KeyEvent::from(Key::Enter),
            &mut capture_tx
        ));
        assert!(rt.state.mix.routing_entry.is_none());
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0].db, -3.);
        Ok(())
    }

    #[test]
    fn typed_pan_suffix_stays_in_entry_and_focus_returns_on_commit_and_cancel() -> anyhow::Result<()>
    {
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        let before = rt.state.song.doc().clone();
        rt.frame(0.0);
        rt.click(&format!("mix-readout-pan-{id}"));
        rt.frame(0.016);
        let field = format!("mix-entry-pan-{id}");
        assert_eq!(focused_key(&rt).as_deref(), Some(field.as_str()));

        for typed in ["2", "5"] {
            key(&mut rt, Key::Text(typed.into()));
        }
        let other = rt.state.song.doc().tracks()[1].id();
        rt.state.song.ctl.set_pan(other, 0.5)?;
        rt.update(|s, tx| {
            let _ = poll(s, tx);
        });
        rt.frame(0.016);
        let shifted_r = KeyEvent {
            key: Key::Text("R".into()),
            mods: rune::Mods::SHIFT,
        };
        rt.key(shifted_r.clone());
        rt.key_up(shifted_r);
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .mix
                .entry
                .as_ref()
                .map(|entry| entry.edit.text.as_str()),
            Some("25R"),
            "the complete typed pan suffix must remain in the exact-entry field"
        );
        assert!(
            rt.state.mix.popup.is_none(),
            "typed R must not open a routing popup: {:?}",
            rt.state.mix.popup
        );
        assert_eq!(focused_key(&rt).as_deref(), Some(field.as_str()));

        rt.state.song.ctl.set_pan(other, -0.5)?;
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.entry.is_none());
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        let committed_row = rt.state.mix.control_row;
        key(&mut rt, Key::Down);
        assert_ne!(
            rt.state.mix.control_row, committed_row,
            "mixer bank keys must rove again after the commit restores focus"
        );

        rt.click(&format!("mix-readout-pan-{id}"));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some(field.as_str()));
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.entry.is_none());
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        key(&mut rt, Key::Down);
        assert_ne!(
            rt.state.mix.control_row, committed_row,
            "mixer bank keys must rove again after cancellation restores focus"
        );
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
        assert!(!Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn narrow_pan_entry_field_spans_the_strip_row() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        rt.click(&format!("mix-readout-pan-{id}"));
        rt.frame(0.016);
        let key = format!("mix-entry-pan-{id}");
        let field = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key.as_str()))
            .expect("the pan entry mounts in place of the readout");
        assert!(
            field.rect[2] >= 80.0,
            "a narrow strip is 104 wide; the transient entry must span the row rather than the readout's tail: {:.1}",
            field.rect[2]
        );
        Ok(())
    }

    #[test]
    fn pan_entry_draft_and_focus_survive_strip_scroll() -> anyhow::Result<()> {
        let mut rt = narrow_scroll_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        rt.click(&format!("mix-readout-pan-{id}"));
        rt.frame(0.016);
        assert!(
            rt.state
                .mix
                .entry
                .as_ref()
                .is_some_and(|entry| entry.target == Target::Pan(id)),
            "the pan entry opens"
        );
        rt.paste("25L");
        rt.frame(0.016);
        let strip = format!("mix-strip-{id}");
        assert!(rt.find(&strip).is_some());
        scroll_strip_out(&mut rt, &strip);
        assert!(
            rt.find(&strip).is_none(),
            "the strip really left the virtualization window"
        );
        assert!(
            rt.state
                .mix
                .entry
                .as_ref()
                .is_some_and(|entry| entry.target == Target::Pan(id) && entry.edit.text == "25L"),
            "scrolling a strip away must not destroy an in-progress draft: {:?}",
            rt.state.mix.entry.as_ref().map(|entry| &entry.edit.text)
        );
        for _ in 0..40 {
            if rt.find(&strip).is_some() {
                break;
            }
            scroll_channel_bank(&mut rt, 220.0);
        }
        assert!(rt.find(&strip).is_some(), "the strip returns");
        rt.frame(0.016);
        let entry = format!("mix-entry-pan-{id}");
        assert!(
            rt.find(&entry).is_some(),
            "the entry field remounts with its draft"
        );
        assert_eq!(
            rt.state
                .mix
                .entry
                .as_ref()
                .map(|entry| entry.edit.text.as_str()),
            Some("25L"),
            "the draft text itself survives the round trip"
        );
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some(entry.as_str()),
            "focus returns to the draft the user was typing"
        );
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.song.doc().tracks()[0].pan(), -0.25);
        Ok(())
    }

    #[test]
    fn solo_state_repaints_after_strip_scroll_cycle() -> anyhow::Result<()> {
        let mut rt = narrow_scroll_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        rt.click(&format!("mix-solo-{id}"));
        rt.frame(0.016);
        assert!(rt.state.song.doc().tracks()[0].solo());
        let strip = format!("mix-strip-{id}");
        scroll_strip_out(&mut rt, &strip);
        assert!(rt.find(&strip).is_none());
        assert!(
            rt.state.song.doc().tracks()[0].solo(),
            "a hidden strip's solo keeps acting on the mix"
        );
        for _ in 0..40 {
            if rt.find(&strip).is_some() {
                break;
            }
            scroll_channel_bank(&mut rt, 220.0);
        }
        assert!(rt.find(&strip).is_some());
        let tree = rt.accessibility_json();
        let node = accessibility_node(&tree, &format!("mix-solo-{id}")).expect("solo repaints");
        let states: Vec<&str> = node
            .get("states")
            .and_then(|states| states.as_array())
            .map(|states| states.iter().filter_map(|state| state.as_str()).collect())
            .unwrap_or_default();
        assert!(
            states.contains(&"checked"),
            "the repainted strip shows the solo state it never lost: {states:?}"
        );
        Ok(())
    }

    #[test]
    fn group_mix_noncontiguous_marks_adjust_both_axes_in_one_undo() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let projection = bank::Projection::for_view(&rt.state);
        let [a, skip, b] =
            [0, 1, 2].map(|i| rt.state.song.doc().tracks()[projection.channels[i]].id());
        for (id, db, pan) in [(a, -12., -0.5), (b, -6., 0.25)] {
            rt.state.song.ctl.set_volume(id, db)?;
            rt.state.song.ctl.set_pan(id, pan)?;
        }
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        rt.click(&format!("mix-mark-{a}"));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        key(&mut rt, Key::Right);
        key(&mut rt, Key::Right);
        key(&mut rt, Key::Text("x".into()));
        assert_eq!(bank_active_descendant(&rt), Some(format!("mix-select-{b}")));
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref() == Some("Group 2 · G"))
        );
        key(&mut rt, Key::End);
        key(&mut rt, Key::Text("x".into()));
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        assert_eq!(group::count(&rt.state), 2);
        assert!(rt.find("mix-mark-master").is_none());
        key(&mut rt, Key::Text("g".into()));
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-group-db"));
        assert!(accessibility_node(&rt.accessibility_json(), "mix-group-pan").is_some());
        #[cfg(feature = "workspace-experimental")]
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("wui-ngr-mix-summary")
                && e.text.as_deref().is_some_and(|s| {
                    s.contains("gain mixed") && s.contains("pan mixed -50.0…+25.0%")
                })
        }));
        rt.paste("+3 dB");
        key(&mut rt, Key::Tab);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-group-pan"));
        rt.paste("-25%");
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        assert_eq!(group::count(&rt.state), 0);
        let after = rt.state.song.doc().clone();
        for (id, db, pan) in [(a, -9., -0.75), (b, -3., 0.)] {
            let track = after.track(id).unwrap();
            assert_eq!((track.volume_db().get(), track.pan()), (db, pan));
        }
        assert!(Arc::ptr_eq(
            before.track(skip).unwrap(),
            after.track(skip).unwrap()
        ));
        assert!(Arc::ptr_eq(before.master(), after.master()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.state.song.ctl.redo()?);
        assert!(Arc::ptr_eq(&after, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn group_mix_keyboard_combines_absolute_gain_relative_pan_and_mixed_switches()
    -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let ids @ [a, b] = [0, 1].map(|i| rt.state.song.doc().tracks()[i].id());
        let bus = rt.state.song.ctl.add_return(ReturnKind::Group)?;
        rt.state.song.ctl.set_mix_output(a, Some(bus))?;
        rt.state.song.ctl.set_volume(a, f32::NEG_INFINITY)?;
        rt.state.song.ctl.set_volume(b, -6.)?;
        rt.state.song.ctl.set_pan(a, -0.5)?;
        rt.state.song.ctl.set_pan(b, 0.75)?;
        rt.state.song.ctl.set_mute(a, true)?;
        rt.state.song.ctl.set_solo(b, true)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        for id in ids {
            rt.click(&format!("mix-mark-{id}"));
            rt.frame(0.016);
        }
        key(&mut rt, Key::Text("g".into()));
        for expected in [
            "Mute 1/2 · Keep",
            "Solo 1/2 · Keep",
            "Gain -144.00…+12.00 dB · Pan -50.00…+25.00% · −∞ stays silent",
        ] {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| !e.exiting && e.text.as_deref() == Some(expected)),
                "{expected}"
            );
        }
        rt.paste("0 dB");
        key(&mut rt, Key::Tab);
        rt.paste("+25%");
        for (control, presses) in [
            ("gain-mode", 1),
            ("pan-mode", 0),
            ("mute", 2),
            ("solo", 1),
            ("output", 1), // Keep → Master
            ("clear", 0),
            ("cancel", 0),
            ("apply", 1),
        ] {
            key(&mut rt, Key::Tab);
            assert_eq!(focused_key(&rt), Some(format!("mix-group-{control}")));
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            for _ in 0..presses {
                key(&mut rt, Key::Enter);
            }
        }
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        for (id, pan) in [(a, -0.25), (b, 1.)] {
            let track = rt.state.song.doc().track(id).unwrap();
            assert_eq!((track.volume_db(), track.pan()), (Db::UNITY, pan));
            assert!(!track.mute() && track.solo());
            assert_eq!(routing_strip(&rt.state, id).unwrap().output, None);
        }
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn group_output_rejects_a_cycle_then_routes_to_the_next_bus_in_one_edit() -> anyhow::Result<()>
    {
        let mut rt = studio_runtime()?;
        let [a, b] = [0, 1].map(|i| rt.state.song.doc().tracks()[i].id());
        let key_bus = rt.state.song.ctl.add_return(ReturnKind::Group)?;
        rt.state.song.ctl.add_return(ReturnKind::Empty)?;
        let safe = rt.state.song.ctl.add_return(ReturnKind::Group)?;
        rt.state.song.ctl.set_mix_duck(b, Some(key_bus), 6.)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        for id in [a, b] {
            rt.click(&format!("mix-mark-{id}"));
            rt.frame(0.016);
        }
        key(&mut rt, Key::Text("g".into()));
        rt.paste("+1");
        for button in ["output", "output", "apply"] {
            rt.click(&format!("mix-group-{button}"));
            rt.frame(0.016);
        }
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-group-output"));
        assert!(rt.find("mix-group-error").is_some());
        key(&mut rt, Key::Enter);
        rt.click("mix-group-apply");
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        for id in [a, b] {
            assert_eq!(routing_strip(&rt.state, id).unwrap().output, Some(safe));
            assert_eq!(
                rt.state.song.doc().track(id).unwrap().volume_db().get(),
                before.track(id).unwrap().volume_db().get() + 1.
            );
        }
        assert_eq!(
            routing_strip(&rt.state, b).unwrap().duck.source,
            Some(key_bus)
        );
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn group_mix_pointer_entry_rejects_whole_move_and_undo_aba() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let [a, b] = [0, 1].map(|i| rt.state.song.doc().tracks()[i].id());
        rt.state.song.ctl.set_volume(a, -8.)?;
        rt.state.song.ctl.set_volume(b, 5.)?;
        let before = rt.state.song.doc().clone();
        rt.frame(0.);
        for id in [a, b] {
            rt.click(&format!("mix-mark-{id}"));
            rt.frame(0.016);
        }
        rt.click("mix-group-edit");
        rt.frame(0.016);
        rt.paste("+2");
        rt.click("mix-group-mute");
        rt.frame(0.016);
        rt.click("mix-group-apply");
        rt.frame(0.016);
        assert!(rt.find("mix-group-error").is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        key(&mut rt, Key::Escape);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(group::count(&rt.state), 2);
        rt.click("mix-group-edit");
        rt.frame(0.016);
        rt.paste("-1");
        rt.state.song.ctl.set_volume(a, -10.)?;
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("mix-group-apply");
        rt.frame(0.016);
        assert_eq!(group::count(&rt.state), 0);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.state.song.ctl.redo()?);
        Ok(())
    }

    #[test]
    fn group_mix_compact_pointer_pan_only_keeps_faders_and_focus() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(super::super::score::Score::load(&path, true)?);
        let ids = [0, 1].map(|i| s.song.doc().tracks()[i].id());
        s.song.ctl.set_pan(ids[0], -0.75)?;
        s.song.ctl.set_pan(ids[1], 1.)?;
        s.song.ctl.set_mute(ids[0], true)?;
        let before = s.song.doc().clone();
        let mut rt = Runtime::new(
            s,
            |s, _| view(s, 680., 180.),
            (680., 180.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        #[cfg(feature = "workspace-experimental")]
        {
            rt.click("mix-detail-toggle");
            rt.frame(0.016);
        }
        for id in ids {
            rt.click(&format!("mix-mark-{id}"));
            rt.frame(0.016);
        }
        assert_eq!(group::count(&rt.state), 2);
        rt.click("mix-group-edit");
        rt.frame(0.016);
        rt.click("mix-group-pan-mode");
        rt.frame(0.016);
        rt.click("mix-group-pan");
        rt.paste("12.5%");
        rt.click("mix-group-apply");
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(
            bank_active_descendant(&rt),
            Some(format!("mix-select-{}", ids[1]))
        );
        for id in ids {
            let now = rt.state.song.doc().track(id).unwrap();
            assert_eq!(now.pan(), 0.125);
            assert_eq!(now.volume_db(), before.track(id).unwrap().volume_db());
            assert_eq!(now.mute(), before.track(id).unwrap().mute());
        }
        key(&mut rt, Key::Text("x".into()));
        assert_eq!(group::count(&rt.state), 1);
        key(&mut rt, Key::Escape);
        assert_eq!(group::count(&rt.state), 0);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn point_keyboard_edits_gain_offset_only_and_explains_locked_channel() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.state.song.ctl.set_track_locked(id, true)?;
        rt.frame(0.);
        rt.click("mix-point-open");
        rt.frame(0.016);
        assert!(rt.state.notice.contains("Unlock"));
        assert!(rt.find("mix-point-value").is_none());
        rt.state.song.ctl.set_track_locked(id, false)?;
        let before = rt.state.song.doc().clone();
        rt.frame(0.016);
        rt.click(&format!("mix-select-{id}"));
        rt.frame(0.016);
        key(&mut rt, Key::Text("p".into()));
        rt.paste("+3.25 dB");
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        let track = rt.state.song.doc().track(id).unwrap();
        assert_eq!(track.volume_db(), before.track(id).unwrap().volume_db());
        assert_eq!(v2::Patch::read(track).unwrap().volume[0].value, 3.25);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn point_precision_pins_tick_scales_khz_and_preserves_group_routing() -> anyhow::Result<()> {
        let (mut rt, tracks, bus, _) = grouped_runtime()?;
        let id = tracks[0];
        rt.state.mix.cursor = Some(MixerStrip::Track(id));
        rt.state.position = 480;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        rt.click("mix-point-open");
        rt.frame(0.016);
        rt.click("mix-point-lane-2");
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-point-value"));
        assert!(rt.find("wui-apr-mix-point-reset").is_none());
        rt.paste("1.25 kHz");
        rt.state.position = 960;
        rt.frame(0.016);
        assert!(rt.find("wui-apr-mix-point-pending").is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("wui-apr-mix-point-submit");
        rt.frame(0.016);
        let patch = v2::Patch::read(rt.state.song.doc().track(id).unwrap()).unwrap();
        assert_eq!(patch.output, Some(bus));
        assert_eq!(patch.cutoff.len(), 1);
        assert_eq!((patch.cutoff[0].tick, patch.cutoff[0].value), (480, 1250.));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn point_precision_refuses_invalid_pan_resets_only_offset_and_retires_on_undo()
    -> anyhow::Result<()> {
        use rizzdaw_rune::controller::routing::MixAutomationLane;
        let mut rt = studio_runtime()?;
        let id = rt.state.song.doc().tracks()[0].id();
        rt.state.mix.cursor = Some(MixerStrip::Track(id));
        rt.state.mix.control_row = MixerControlRow::Pan;
        rt.state.position = 120;
        rt.state.song.ctl.set_pan(id, 0.25)?;
        rt.state.song.ctl.edit_mix_automation(
            id,
            MixAutomationLane::Pan,
            None,
            Some(rizz_engine::mix::Point {
                tick: 120,
                value: -0.5,
            }),
        )?;
        let before = rt.state.song.doc().clone();
        rt.frame(0.);
        rt.click("mix-point-open");
        rt.frame(0.016);
        rt.paste("+1.01");
        key(&mut rt, Key::Enter);
        assert!(rt.find("mix-point-error").is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("wui-apr-mix-point-reset");
        rt.frame(0.016);
        let track = rt.state.song.doc().track(id).unwrap();
        assert_eq!(track.pan(), 0.25);
        assert_eq!(v2::Patch::read(track).unwrap().pan[0].value, 0.);
        let reset = rt.state.song.doc().clone();
        rt.click("mix-point-open");
        rt.frame(0.016);
        rt.paste("-0.75");
        rt.state.song.ctl.set_mute(id, true)?;
        assert!(rt.state.song.ctl.undo()?);
        key(&mut rt, Key::Enter);
        assert!(Arc::ptr_eq(&reset, rt.state.song.doc()));
        assert!(rt.find("mix-point-unavailable").is_some());
        assert!(rt.state.song.ctl.redo()?);
        Ok(())
    }

    #[test]
    fn compact_precision_pan_is_mounted_validated_and_undoable() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = super::super::score::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut rune::Cx<Studio>| view(s, 1100.0, 220.0),
            (1100.0, 220.0),
            Env::new(true, 1.),
        );
        let first = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        assert!(
            rt.find(&format!("mix-pan-{first}")).is_none(),
            "the pan row is genuinely hidden at this height"
        );
        rt.click(&format!("mix-select-{first}"));
        rt.frame(0.016);
        key(&mut rt, Key::Down);
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Pan);
        let before = rt.state.song.doc().clone();
        let readout = format!("mix-precision-pan-{first}");
        assert_eq!(bank_active_descendant(&rt), Some(readout.clone()));
        let field = format!("mix-entry-pan-{first}");
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some(field.as_str()));
        assert!(accessibility_node(&rt.accessibility_json(), &field).is_some());
        rt.paste("125L");
        key(&mut rt, Key::Enter);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(focused_key(&rt).as_deref(), Some(field.as_str()));
        key(&mut rt, Key::Command('a'));
        rt.paste("37.5R");
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.song.doc().track(first).unwrap().pan(), 0.375);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        let changed = rt.state.song.doc().clone();
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.state.song.ctl.redo()?);
        assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        rt.click(&readout);
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some(field.as_str()));
        rt.paste("C");
        key(&mut rt, Key::Escape);
        assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
        key(&mut rt, Key::Down);
        assert_eq!(
            rt.state.mix.control_row,
            MixerControlRow::Switches,
            "bank keys keep roving after cancellation"
        );
        key(&mut rt, Key::Up);
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Pan);
        let pan_before = rt.state.song.doc().tracks()[0].pan();
        key(&mut rt, Key::PageDown);
        assert_ne!(
            rt.state.song.doc().tracks()[0].pan(),
            pan_before,
            "fine and coarse adjustments remain available"
        );
        Ok(())
    }

    #[test]
    fn compact_precision_gain_follows_bank_and_rejects_undo_aba() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = super::super::score::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            |s, _| view(s, 500., 150.),
            (500., 150.),
            Env::new(true, 1.),
        );
        let before = rt.state.song.doc().clone();
        let id = before.tracks()[1].id();
        rt.frame(0.);
        assert!(rt.find(&format!("mix-readout-volume-{id}")).is_none());
        rt.update(|s, tx| {
            s.mix.cursor = Some(MixerStrip::Track(id));
            s.mix.control_row = MixerControlRow::Volume;
            tx.focus("mix-bank", false);
            tx.instant();
        });
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt), Some(format!("mix-entry-volume-{id}")));
        rt.paste("-3.125 dB");
        rt.frame(0.016);
        rt.state
            .song
            .ctl
            .set_mute(id, !before.track(id).unwrap().mute())?;
        assert!(rt.state.song.ctl.undo()?);
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.entry.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert!(rt.state.song.ctl.redo()?);
        assert!(rt.state.song.ctl.undo()?);
        key(&mut rt, Key::Enter);
        rt.paste("-3.125 dB");
        key(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.song.doc().track(id).unwrap().volume_db().get(),
            -3.125
        );
        assert_eq!(
            rt.state.song.doc().tracks()[0].volume_db(),
            before.tracks()[0].volume_db()
        );
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
    #[test]
    fn compact_bottom_slot_hides_routing_instead_of_overlapping_fader() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = super::super::score::Score::load(&path, true)?;
        let id = song.doc().tracks()[0].id();
        let mut compact = Runtime::new(
            Studio::new(song),
            |s, _| view(s, 1100.0, 220.0),
            (1100.0, 220.0),
            Env::new(true, 1.),
        );
        compact.frame(0.0);
        assert!(
            compact.find(&format!("mix-routes-{id}")).is_none(),
            "a bottom-slot-height strip must not paint overlapping routing rows"
        );
        assert!(compact.find(&format!("mix-volume-{id}")).is_some());

        let mut full = studio_runtime()?;
        let full_id = full.state.song.doc().tracks()[0].id();
        full.frame(0.0);
        assert!(full.find(&format!("mix-routes-{full_id}")).is_some());
        Ok(())
    }

    #[test]
    fn compact_strips_stay_contained_inside_the_bank() -> anyhow::Result<()> {
        // Linux review: the 220 pt strip floor means a bottom-slot client under
        // 276 pt cannot contain the bank, and the fixed section geometry needs
        // 293 pt per strip. At every compressed height the strip internals must
        // shrink instead of overflowing: the bank fits its client, every strip
        // fits the bank, and fader controls stay above their readouts.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        fn sized_view(s: &Studio, _: &mut rune::Cx<Studio>) -> El {
            COMPACT_PANEL_H.with(|h| view(s, 1100.0, h.get()))
        }
        for panel_h in [220.0f32, 190.0, 160.0] {
            COMPACT_PANEL_H.with(|h| h.set(panel_h));
            let song = super::super::score::Score::load(&path, true)?;
            let mut rt = Runtime::new(
                Studio::new(song),
                sized_view,
                (1100.0, panel_h),
                Env::new(true, 1.),
            );
            rt.frame(0.0);
            let elements = rt.elements();
            let rect = |key: &str| -> Option<[f32; 4]> {
                elements
                    .iter()
                    .find(|el| el.key.as_deref() == Some(key))
                    .map(|el| el.rect)
            };
            let bank = rect("mix-bank").expect("the bank itself must exist");
            assert!(
                bank[1] >= 0.0 && bank[1] + bank[3] <= panel_h + 0.5,
                "the bank must fit its {panel_h} pt client: bank rect {bank:?}"
            );
            let master = rect("mix-strip-master").expect("the master strip must exist");
            let ceiling = rect("mix-master-ceiling").expect("compact master estimate");
            assert!(
                ceiling[1] >= master[1] + 24. && ceiling[1] + ceiling[3] <= master[1] + PAN_Y,
                "estimate must clear the compact title and clipped sample counter: {ceiling:?}"
            );
            assert!(
                master[1] + master[3] <= bank[1] + bank[3] + 0.5,
                "the master strip must fit inside the bank at {panel_h}: strip {master:?} bank {bank:?}"
            );
            // Channel strips share the master strip's vertical extent.
            let track = rt.state.song.doc().tracks()[0].id();
            let strip = rect(&format!("mix-strip-{track}")).expect("a channel strip must exist");
            assert!(
                strip[1] + strip[3] <= bank[1] + bank[3] + 0.5,
                "channel strips must fit inside the bank at {panel_h}: strip {strip:?} bank {bank:?}"
            );
            let strip_bottom = strip[1] + strip[3];
            // The fader control stays inside the strip and above its readout,
            // which itself ends inside the strip.
            let fader = rect(&format!("mix-volume-{track}")).expect("the fader must exist");
            // Compression tiers hide the readout and peak rows at degenerate
            // heights (both stay reachable through the roving composite). When
            // mounted, they must fit inside the strip below the fader.
            let readout = rect(&format!("mix-readout-volume-{track}"));
            let peak = rect(&format!("mix-peak-{track}"));
            if let Some(readout) = readout {
                assert!(
                    fader[1] + fader[3] <= readout[1] + 0.5,
                    "the fader must end above the readout at {panel_h}: fader {fader:?} readout {readout:?}"
                );
                assert!(
                    readout[1] + readout[3] <= strip_bottom + 0.5,
                    "the readout must fit inside the strip at {panel_h}: readout {readout:?} strip bottom {strip_bottom}"
                );
            }
            if let Some(peak) = peak {
                assert!(
                    peak[1] + peak[3] <= strip_bottom + 0.5,
                    "the peak row must fit inside the strip at {panel_h}: peak {peak:?} strip bottom {strip_bottom}"
                );
            }
            // Mute and solo keep their minimum hit targets at every height.
            let mute = rect(&format!("mix-mute-{track}")).expect("the mute button must exist");
            assert!(
                mute[3] >= 24.0 && mute[1] + mute[3] <= strip_bottom + 0.5,
                "the switch row must keep its hit target inside the strip at {panel_h}: {mute:?}"
            );
            // The fader cap keeps a grabbable hit target wherever the tier
            // structure leaves vertical room for one; below that floor the
            // vestigial fader stays contained and the composite keeps volume
            // keyboard-editable.
            let strip_h = strip[3];
            if strip_h >= 143.0 {
                assert!(
                    fader[3] >= 12.0,
                    "the fader hit target must stay grabbable at {panel_h} (strip {strip_h}): height {}",
                    fader[3]
                );
            }
        }
        Ok(())
    }

    #[test]
    fn compact_mixer_points_to_post_fader_sends_and_names_the_routed_tap() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(0)?;
        let picker = send_target_key(source, 0);
        rt.set_viewport((1100., 220.), 1.);
        rt.frame(0.);
        assert!(rt.find(&picker).is_none());
        #[cfg(feature = "workspace-experimental")]
        {
            assert!(detail_text(&rt, "mix-route-summary").contains("+ Send"));
            assert!(!rt.elements().iter().any(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|s| s.contains("Make Mixer taller"))
            }));
        }
        #[cfg(not(feature = "workspace-experimental"))]
        assert!(
            rt.elements().iter().any(|e| {
                e.rect[2] > 0.
                    && e.text
                        .as_deref()
                        .is_some_and(|text| text.contains("taller") && text.contains("+ Send"))
            }),
            "the short mixer must explain how to reveal sends"
        );

        rt.set_viewport((1100., 430.), 1.);
        rt.frame(0.016);
        rt.click("mix-add-return");
        rt.frame(0.016);
        rt.click("mix-add-return-reverb");
        rt.frame(0.016);
        let destination = rt.state.song.doc().tracks().last().unwrap().id();
        let before = rt.state.song.ctl.undo_stack().undo_len();
        let name = |rt: &Runtime<Studio>| {
            let tree = rt.accessibility_json();
            accessibility_node(&tree, &picker).unwrap()["name"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert!(name(&rt).contains("Post-fader"));
        rt.click(&picker);
        rt.frame(0.016);
        assert!(rt.find(&format!("mix-send-tap-post-{source}")).is_some());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before);
        rt.click(&format!("mix-send-choice-{source}-0-{destination}"));
        rt.frame(0.016);
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert_eq!(patch.sends[0].target, destination);
        assert_eq!(patch.sends[0].tap, v2::Tap::PostFader);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 1);
        assert!(name(&rt).contains("Reverb") && name(&rt).contains("Post-fader"));

        rt.click(&picker);
        rt.frame(0.016);
        rt.click(&format!("mix-send-tap-pre-{source}"));
        rt.frame(0.016);
        key(&mut rt, Key::Escape);
        assert!(name(&rt).contains("Pre-fader"));
        rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
        rt.frame(0.016);
        assert!(name(&rt).contains("Post-fader"));
        Ok(())
    }

    #[test]
    fn send_rows_collapse_expand_and_expose_append_slot() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(3)?;
        rt.frame(0.0);
        assert!(rt.find(&send_target_key(source, 0)).is_some());
        assert!(rt.find(&send_target_key(source, 1)).is_some());
        assert!(rt.find(&send_target_key(source, 2)).is_none());
        assert!(rt.find(&send_target_key(source, 3)).is_none());
        assert!(rt.find(&format!("mix-send-expander-{source}")).is_some());

        rt.click(&format!("mix-send-expander-{source}"));
        rt.frame(0.016);
        assert!(rt.state.mix.expanded_sends.contains(&source));
        assert!(rt.find(&send_target_key(source, 2)).is_some());
        assert!(
            rt.find(&send_target_key(source, 3)).is_some(),
            "the expanded control row exposes the next empty slot"
        );

        rt.click(&format!("mix-send-expander-{source}"));
        rt.frame(0.016);
        assert!(!rt.state.mix.expanded_sends.contains(&source));
        assert!(rt.find(&send_target_key(source, 2)).is_none());
        assert!(rt.find(&send_target_key(source, 3)).is_none());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r11_compact_routes_edit_a_hidden_send_and_show_its_return() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(3)?;
        rt.set_viewport((1100., 220.), 1.);
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let fader = format!("mix-volume-{source}");
        let position = rt.find(&fader).unwrap();
        assert!(rt.find(&send_target_key(source, 0)).is_none());
        assert_eq!(detail_text(&rt, &format!("mix-route-count-{source}")), "→3");
        let summary = detail_text(&rt, "mix-route-summary");
        assert!(summary.contains("3 sends") && summary.contains("Return 1"));
        rt.click("mix-route-open");
        rt.frame(0.016);
        let third = detail_text(&rt, "mix-route-slot-2");
        assert!(third.contains("Return 3") && third.contains("Post") && third.contains("-12"));
        rt.click("mix-route-edit-2");
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-send-search"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click(&format!("mix-send-tap-pre-{source}"));
        rt.frame(0.016);
        key(&mut rt, Key::Escape);
        key(&mut rt, Key::Escape);
        let strip = routing_strip(&rt.state, source).unwrap();
        assert!(!strip.sends[0].pre && !strip.sends[1].pre && strip.sends[2].pre);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert_eq!(rt.find(&fader), Some(position));
        assert!(detail_text(&rt, "mix-route-summary").contains("Pre"));
        key(&mut rt, Key::Text("r".into()));
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-route-edit-2"));
        key(&mut rt, Key::Escape);
        rt.update(move |s, tx| move_mixer_cursor(s, MixerStrip::Track(returns[2]), tx));
        rt.frame(0.016);
        let summary = detail_text(&rt, "mix-route-summary");
        assert!(summary.contains("Carbon break") && summary.contains("Pre"));
        rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(detail_text(&rt, "mix-route-summary").contains("Post"));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r12_dirty_forge_blocks_picker_commit_and_both_return_paths() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("Song.rizz"))?;
        let (mut rt, source, returns) = routing_runtime_at(&path, 1, (1100., 430.))?;
        let instrument = rt.state.song.ctl.add_forge_track("Gold Finch")?;
        rt.state.song.reindex();
        let lane = rt.state.song.doc().tracks().len() - 1;
        rt.state.select_track(lane);
        crate::forge::open_first_editor(&mut rt.state);
        crate::forge::stop_audition(&mut rt.state);
        rt.state.mix.cursor = Some(MixerStrip::Track(source));
        rt.frame(0.);
        rt.click(&send_target_key(source, 0));
        rt.frame(0.016);
        assert!(rt.find("mix-send-search").is_some());
        // A draft can become dirty while the unchanged picker is still mounted.
        assert!(crate::forge::select_for_editor(
            &mut rt.state,
            instrument,
            "Ballast"
        ));
        assert!(crate::forge::pending(&rt.state));
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let selection = (rt.state.track, rt.state.clip, rt.state.anchor);
        rt.click(&format!("mix-send-choice-{source}-0-{}", returns[1]));
        rt.frame(0.016);
        assert!(rt.state.notice.contains("Forge"));
        assert!(rt.state.mix.chooser.ui.pending_source.is_some());
        assert_eq!(rt.state.mix.chooser.ui.gesture_seq, 0);
        rt.click(&format!("mix-send-tap-pre-{source}"));
        rt.frame(0.016);
        assert_eq!(rt.state.mix.sends.ui.gesture_seq, 0);
        key(&mut rt, Key::Escape);
        key(&mut rt, Key::Escape);
        rt.click("mix-route-open");
        rt.frame(0.016);
        rt.click("mix-route-reverb");
        rt.frame(0.016);
        assert!(rt.find("mix-route-reverb").is_some());
        key(&mut rt, Key::Escape);
        rt.click("mix-add-return");
        rt.frame(0.016);
        rt.click("mix-add-return-delay");
        rt.frame(0.016);
        assert_eq!(rt.state.mix.popup, Some(RoutingPopup::AddReturn));
        assert!(crate::forge::pending(&rt.state));
        assert_eq!((rt.state.track, rt.state.clip, rt.state.anchor), selection);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    #[test]
    fn r12_strings_draft_survives_return_creation_and_incoming_gain_attempts() -> anyhow::Result<()>
    {
        let (mut rt, source, returns) = routing_runtime(1)?;
        let doc = rt.state.song.doc().clone();
        rt.state.song.ctl.add_manifold_track(&doc)?;
        rt.state.song.reindex();
        let lane = rt.state.song.doc().tracks().len() - 1;
        rt.state.select_track(lane);
        rt.state.mix.cursor = Some(MixerStrip::Track(returns[0]));
        rt.frame(0.);
        rt.click("mix-route-open");
        rt.frame(0.016);
        rt.click("mix-route-feed-0");
        rt.frame(0.016);
        crate::native_part::discovery::stage(&mut rt.state, "Glass Bow")
            .map_err(anyhow::Error::msg)?;
        assert!(crate::native_part::discovery::busy(&rt.state));
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let gain = format!("wui-send-{source}-gain-{}-up", returns[0]);
        assert!(rt.find(&gain).is_some());
        rt.click(&gain);
        rt.frame(0.016);
        assert!(rt.state.notice.contains("Strings"));
        assert_eq!(rt.state.mix.sends.ui.gesture_seq, 0);
        key(&mut rt, Key::Escape);
        key(&mut rt, Key::Escape);
        rt.click("mix-add-return");
        rt.frame(0.016);
        rt.click("mix-add-return-empty");
        rt.frame(0.016);
        assert_eq!(rt.state.mix.popup, Some(RoutingPopup::AddReturn));
        assert!(crate::native_part::discovery::busy(&rt.state));
        assert_eq!(rt.state.track, lane);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r12_held_badge_cannot_open_a_fallback_after_folding() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(1)?;
        let group = rt.state.song.ctl.add_return(ReturnKind::Group)?;
        rt.state.song.ctl.set_mix_output(source, Some(group))?;
        let other = rt.state.song.doc().tracks()[1].id();
        rt.set_viewport((1100., 220.), 1.);
        rt.frame(0.);
        rt.click(&format!("mix-select-{other}"));
        rt.frame(0.016);
        let (x, y) = rt.find(&format!("mix-route-badge-{source}")).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        let revision = rt.state.song.ctl.document_revision();
        set_group_fold(&mut rt.state, group, true);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert!(rt.state.mix.popup.is_none());
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(other)));
        assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), other);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r12_return_rows_edit_the_source_slot_and_undo_in_place() -> anyhow::Result<()> {
        let (mut rt, first, returns) = routing_runtime(2)?;
        let bus = returns[1];
        let second = rt.state.song.doc().tracks()[1].id();
        rt.state.song.ctl.set_mix_send(second, Some(bus), -7.)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.set_viewport((680., 220.), 1.);
        rt.frame(0.);
        rt.update(move |s, tx| move_mixer_cursor(s, MixerStrip::Track(bus), tx));
        rt.frame(0.016);
        rt.click("mix-route-open");
        rt.frame(0.016);
        let first_row = detail_text(&rt, "mix-route-feed-0-label");
        assert!(first_row.contains("Carbon break") && first_row.contains("Send 2"));
        key(&mut rt, Key::Down);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-route-feed-1"));
        assert!(detail_text(&rt, "mix-route-feed-1-label").contains("Soft sub"));
        rt.click("mix-route-feed-0");
        rt.frame(0.016);
        assert_eq!(
            rt.state.mix.popup,
            Some(RoutingPopup::Send {
                track: first,
                index: 1
            })
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click(&format!("mix-send-tap-pre-{first}"));
        rt.frame(0.016);
        key(&mut rt, Key::Escape);
        key(&mut rt, Key::Escape);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(bus)));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let strip = routing_strip(&rt.state, first).unwrap();
        assert!(!strip.sends[0].pre && strip.sends[1].pre);
        assert!(!routing_strip(&rt.state, second).unwrap().sends[0].pre);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r12_send_here_requires_confirmation_and_respects_feedback() -> anyhow::Result<()> {
        for blocked in [false, true] {
            let (mut rt, source, returns) = routing_runtime(1)?;
            let bus = returns[1];
            if blocked {
                rt.state.song.ctl.set_mix_duck(source, Some(bus), 6.)?;
            }
            let before = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            rt.frame(0.);
            rt.click(&format!("mix-select-{bus}"));
            rt.frame(0.016);
            key(&mut rt, Key::Text("r".into()));
            assert_eq!(focused_key(&rt).as_deref(), Some("mix-route-here"));
            key(&mut rt, Key::Enter);
            assert_eq!(focused_key(&rt).as_deref(), Some("mix-route-source-0"));
            key(&mut rt, Key::Enter);
            assert_eq!(focused_key(&rt).as_deref(), Some("mix-send-search"));
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            key(&mut rt, Key::Enter);
            if blocked {
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                assert!(detail_text(&rt, "mix-send-count").contains("Feeds this track"));
            } else {
                let strip = routing_strip(&rt.state, source).unwrap();
                assert_eq!(strip.sends[0].target, returns[0]);
                assert_eq!(
                    strip.sends[1],
                    SendSlot {
                        target: bus,
                        db: -12.,
                        pre: false
                    }
                );
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
                assert!(rt.state.song.ctl.undo()?);
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            }
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r12_held_incoming_or_guided_row_cannot_follow_an_undo_aba() -> anyhow::Result<()> {
        for guided in [false, true] {
            let (mut rt, source, returns) = routing_runtime(1)?;
            let bus = returns[0];
            rt.frame(0.);
            rt.click(&format!("mix-select-{bus}"));
            rt.frame(0.016);
            rt.click("mix-route-open");
            rt.frame(0.016);
            let row = if guided {
                rt.click("mix-route-here");
                rt.frame(0.016);
                "mix-route-source-0"
            } else {
                "mix-route-feed-0"
            };
            let (x, y) = rt.find(row).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.016);
            let before = rt.state.song.doc().clone();
            rt.state.song.ctl.set_pan(source, 0.25)?;
            assert!(rt.state.song.ctl.undo()?);
            rt.frame(0.016);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            assert!(rt.state.mix.sends.picker.is_none());
            assert!(rt.find("mix-send-search").is_none());
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert!(rt.state.song.ctl.redo()?);
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_send_menu_distinguishes_creation_and_duplicate_existing_returns()
    -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(1)?;
        for &id in &returns {
            rt.state
                .song
                .ctl
                .rename_track(id, "Long shared reverb return")?;
        }
        rt.set_viewport((254., 360.), 1.);
        rt.frame(0.);
        rt.click("mix-route-open");
        rt.frame(0.016);
        let label = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .and_then(|e| e.label.as_deref().map(str::to_owned))
                .unwrap()
        };
        assert!(label(&rt, "mix-route-add").contains("existing return"));
        assert!(label(&rt, "mix-route-reverb").contains("new Reverb return"));
        assert!(label(&rt, "mix-route-delay").contains("new Delay return"));
        let before = rt.state.song.doc().clone();
        rt.click("mix-route-add");
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        for &id in &returns {
            let number = before.tracks().iter().position(|t| t.id() == id).unwrap() + 1;
            let choice = label(&rt, &format!("mix-send-choice-{source}-1-{id}"));
            assert!(choice.contains(&format!("{number:02}  Long shared reverb return")));
        }
        rt.click(&format!("mix-send-choice-{source}-1-{}", returns[1]));
        rt.frame(0.016);
        assert_eq!(
            routing_strip(&rt.state, source).unwrap().sends[1].target,
            returns[1]
        );
        assert_eq!(rt.state.song.doc().tracks().len(), before.tracks().len());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_send_names_follow_the_routed_return_after_renumbering() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(1)?;
        let name = "長い残響ホール · Cafe\u{301} · 🎛️ · Salle de répétition";
        for &id in &returns {
            rt.state.song.ctl.rename_track(id, name)?;
        }
        rt.set_viewport((254., 360.), 1.);
        rt.frame(0.);
        let target = returns[0];
        // Keep the source first; move its connected return into channel 02.
        // Notify the mounted view of the reorder before reading its summary.
        rt.update(|s, _| {
            s.song.ctl.reorder_track(target, 1).unwrap();
            s.song.reindex();
        });
        rt.frame(0.016);
        let label = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .and_then(|e| e.label.as_deref().map(str::to_owned))
                .unwrap()
        };
        let summary = label(&rt, "mix-route-open");
        rt.click("mix-route-open");
        rt.frame(0.016);
        let edit = label(&rt, "mix-route-edit-0");
        rt.click("mix-route-edit-0");
        rt.frame(0.016);
        let option = label(&rt, &format!("mix-send-choice-{source}-0-{target}"));
        assert_eq!(
            routing_strip(&rt.state, source).unwrap().sends[0].target,
            target
        );
        let expected = format!("02  {name}");
        for actual in [option, edit, summary] {
            assert!(
                actual.contains(&expected),
                "expected {expected:?} in {actual:?}"
            );
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r11_wet_return_reviews_the_new_destination_before_a_separate_send() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(1)?;
        rt.set_viewport((680., 220.), 1.);
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click(&format!("mix-select-{source}"));
        rt.frame(0.016);
        let clip = before.track(source).unwrap().clips()[rt.state.clip].id();
        rt.state.edit.group.insert(clip);
        rt.state.anchor += 120;
        let selection = (rt.state.track, rt.state.clip, rt.state.anchor);
        key(&mut rt, Key::Text("r".into()));
        rt.click("mix-route-reverb");
        rt.frame(0.016);
        assert_eq!((rt.state.track, rt.state.clip, rt.state.anchor), selection);
        assert!(rt.state.edit.group.contains(&clip));
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(source)));
        let added = rt.state.song.doc().clone();
        let bus = added.tracks().last().unwrap();
        assert_eq!(bus.devices()[0].params().get("mix"), Some(100.));
        assert_eq!(routing_strip(&rt.state, source).unwrap().sends.len(), 1);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-send-search"));
        let preview = detail_text(&rt, "mix-send-preview");
        assert!(preview.contains("Post") && preview.contains("-12 dB"));
        key(&mut rt, Key::Enter);
        let strip = routing_strip(&rt.state, source).unwrap();
        assert_eq!(strip.sends[1].target, bus.id());
        assert_eq!(strip.sends[1].db, -12.);
        assert!(!strip.sends[1].pre);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r11_routes_refuse_held_creation_after_undo_and_a_ninth_send() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(0)?;
        rt.frame(0.);
        rt.click("mix-route-open");
        rt.frame(0.016);
        let (x, y) = rt.find("mix-route-delay").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        rt.state.song.ctl.set_pan(source, 0.25)?;
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.state.song.ctl.redo()?);

        let (mut rt, _, _) = routing_runtime(8)?;
        rt.frame(0.);
        rt.click("mix-route-open");
        rt.frame(0.016);
        assert!(rt.find("mix-route-edit-7").is_some());
        assert!(rt.find("mix-route-add").is_none());
        assert!(rt.find("mix-route-delay").is_none());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn r11_point_feedback_follows_stored_lanes_and_undo() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(1)?;
        rt.set_viewport((1100., 220.), 1.);
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        rt.click("mix-point-open");
        rt.frame(0.016);
        rt.paste("+2 dB");
        key(&mut rt, Key::Enter);
        let label = |rt: &Runtime<Studio>| {
            accessibility_node(&rt.accessibility_json(), "mix-point-open").unwrap()["name"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert!(label(&rt).contains("Gain 1 · Pan 0 · Low-pass 0"));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Auto 1 · P"))
        );
        assert_eq!(routing_strip(&rt.state, source).unwrap().sends.len(), 1);
        rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(!label(&rt).contains("Gain 1"));
        Ok(())
    }

    #[test]
    fn send_rows_scroll_without_moving_pinned_controls() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(4)?;
        rt.frame(0.0);
        rt.click(&format!("mix-send-expander-{source}"));
        rt.frame(0.016);
        let first_before = rt.find(&send_target_key(source, 0)).unwrap();
        let add_before = rt.find(&send_target_key(source, 4)).unwrap();
        let duck_before = rt.find(&duck_row_key(source)).unwrap();
        let scroll = rt.find(&format!("mix-send-scroll-{source}")).unwrap();
        rt.wheel_xy(scroll.0 + 8.0, scroll.1 + 8.0, 0.0, -80.0);
        rt.frame(0.016);
        let first_after = rt.find(&send_target_key(source, 0)).unwrap();
        let add_after = rt.find(&send_target_key(source, 4)).unwrap();
        let duck_after = rt.find(&duck_row_key(source)).unwrap();
        assert_ne!(
            first_after.1, first_before.1,
            "vertical wheel did not scroll the expanded send rows"
        );
        assert_eq!(
            add_after, add_before,
            "the add/collapse row must remain pinned while send rows scroll"
        );
        assert_eq!(
            duck_after, duck_before,
            "the duck row must remain pinned while send rows scroll"
        );
        Ok(())
    }

    #[test]
    fn held_page_key_repeat_commits_one_history_entry() -> anyhow::Result<()> {
        // Linux review repro: three PageDown events on a volume fader followed
        // by one key-up wrote three history entries. A held repeating key is
        // one gesture: the control previews through the repeats and commits
        // exactly once at the physical release.
        let mut rt = studio_runtime()?;
        let first = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        rt.click(&format!("mix-select-{first}"));
        rt.frame(0.016);
        key(&mut rt, Key::Home);
        // Park the cursor row on the volume fader.
        while rt.state.mix.control_row != MixerControlRow::Volume {
            let before = rt.state.mix.control_row;
            key(&mut rt, Key::Down);
            if rt.state.mix.control_row == before && before == MixerControlRow::Volume {
                break;
            }
            if rt.state.mix.control_row == MixerControlRow::Volume {
                break;
            }
        }
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Volume);
        let volume_before = rt.state.song.doc().track(first).unwrap().volume_db().get();
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();

        // Three repeats, one release — as a held key delivers them.
        for _ in 0..3 {
            rt.key(KeyEvent::from(Key::PageDown));
            rt.frame(0.016);
        }
        rt.key_up(KeyEvent::from(Key::PageDown));
        rt.frame(0.016);

        let volume_after = rt.state.song.doc().track(first).unwrap().volume_db().get();
        assert!(
            volume_after < volume_before,
            "the repeats must step the volume down: {volume_before} -> {volume_after}"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before + 1,
            "three repeats plus one release must commit exactly one history entry"
        );
        Ok(())
    }

    #[test]
    fn held_page_key_keeps_its_control_across_strip_navigation() -> anyhow::Result<()> {
        use MixerControlRow::{Pan, Send, Volume};
        for row in [Volume, Pan, Send(0)] {
            let (mut rt, source, _) = routing_runtime(1)?;
            rt.frame(0.);
            let control = match row {
                Volume => format!("mix-volume-{source}"),
                Pan => format!("mix-pan-{source}"),
                Send(_) => format!("mix-send-level-{source}-0"),
                _ => unreachable!(),
            };
            rt.click(&control);
            rt.frame(0.016);
            assert_eq!(rt.state.mix.control_row, row);
            let before = rt.state.song.doc().clone();
            let next = before.tracks()[1].id();
            let depth = rt.state.song.ctl.undo_stack().undo_len();

            let down = KeyEvent::from(Key::PageDown);
            rt.key(down.clone());
            rt.frame(0.016);
            key(&mut rt, Key::Right);
            assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(next)));
            rt.key(down.clone());
            rt.frame(0.016);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            rt.key_up(down);
            rt.frame(0.016);

            let after = rt.state.song.doc();
            let track = after.track(source).unwrap();
            match row {
                Volume => assert_eq!(
                    track.volume_db().get(),
                    before.tracks()[0].volume_db().get() - 10.
                ),
                Pan => assert_eq!(track.pan(), -0.2),
                Send(_) => assert_eq!(v2::Patch::read(track).unwrap().sends[0].db, -22.),
                _ => unreachable!(),
            }
            assert!(Arc::ptr_eq(&before.tracks()[1], &after.tracks()[1]));
            assert!(!group::busy(&rt.state));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            assert!(rt.state.song.ctl.undo()?);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn send_row_navigation_reveals_rows_inside_the_strip_scroll() -> anyhow::Result<()> {
        // Linux review repro: four sends expanded, Up from the expander selects
        // send 4 but the row never scrolls into view — the virtual cursor sits
        // on clipped content. Row navigation must reveal what it selects.
        let (mut rt, source, _) = routing_runtime(4)?;
        rt.frame(0.0);
        rt.click(&format!("mix-send-expander-{source}"));
        rt.frame(0.016);
        assert!(rt.state.mix.expanded_sends.contains(&source));

        // Park the cursor on the expanded strip's control row, then walk Up
        // into the send rows: the scroll container must move to reveal each.
        let scroll_key = format!("mix-send-scroll-{source}");
        let first_before = rt.find(&send_target_key(source, 0)).unwrap();
        key(&mut rt, Key::Up);
        key(&mut rt, Key::Up);
        for _ in 0..30 {
            rt.frame(0.016);
        }
        assert!(
            matches!(rt.state.mix.control_row, MixerControlRow::Send(_)),
            "Up navigation should land inside the send rows, got {:?}",
            rt.state.mix.control_row
        );
        let first_after = rt.find(&send_target_key(source, 0)).unwrap();
        let _ = rt.find(&scroll_key).unwrap();
        let active_index = match rt.state.mix.control_row {
            MixerControlRow::Send(index) => index,
            _ => unreachable!(),
        };
        let active_y = rt.find(&send_target_key(source, active_index)).unwrap().1;
        // The add/collapse row pins directly below the scroll viewport: a
        // revealed row must sit above it, not clipped underneath.
        let add_y = rt.find(&send_target_key(source, 4)).unwrap().1;
        assert!(
            active_y < add_y,
            "the active send row must be revealed above the pinned controls: row y {active_y}, pinned row y {add_y}"
        );
        assert_ne!(
            first_after.1, first_before.1,
            "revealing a deep send row must scroll the rows within the strip"
        );
        Ok(())
    }

    #[test]
    fn send_level_page_keys_step_the_value_with_one_commit() -> anyhow::Result<()> {
        // Linux review repro: with the cursor on a send level, PageUp/PageDown
        // left the value at -12 dB with no history, and PageDown paged the
        // strip cursor to Master instead. Send levels are routing targets and
        // must edit through the routing dispatch like the fader does through
        // the mixer dispatch.
        let (mut rt, source, _) = routing_runtime(1)?;
        rt.frame(0.0);
        rt.click(&format!(
            "mix-{}",
            RoutingTarget::SendLevel {
                track: source,
                index: 0
            }
            .key()
        ));
        rt.frame(0.016);
        assert_eq!(
            rt.state.mix.control_column, 1,
            "clicking the level control parks the cursor on it"
        );
        let strip_before = rt.state.mix.cursor;
        let before = rt.state.song.ctl.undo_stack().undo_len();
        key(&mut rt, Key::PageUp);
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert!(
            patch.sends[0].db > -12.0,
            "PageUp must raise the send level from -12 dB, got {}",
            patch.sends[0].db
        );
        assert_eq!(
            rt.state.mix.cursor, strip_before,
            "PageUp on a value control must not page the strip cursor"
        );
        key(&mut rt, Key::PageDown);
        key(&mut rt, Key::PageDown);
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert!(
            patch.sends[0].db < -12.0 + 10.0,
            "two PageDowns must net below the PageUp result"
        );
        assert_eq!(
            rt.state.mix.cursor, strip_before,
            "PageDown must never jump the cursor to Master"
        );
        assert!(
            rt.state.song.ctl.undo_stack().undo_len() > before,
            "send-level page edits must commit to history"
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_chooser_bounds_rows_and_routes_a_keyboard_search_beyond_page_one() -> anyhow::Result<()>
    {
        use crate::workspace_ui::route_chooser::MAX_MOUNTED_ROWS;
        let (mut rt, source, _) = routing_runtime(0)?;
        for _ in 0..MAX_MOUNTED_ROWS {
            rt.state.song.ctl.add_return(ReturnKind::Empty)?;
        }
        let last = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
        let query = rt
            .state
            .song
            .doc()
            .track(last)
            .unwrap()
            .name()
            .to_uppercase();
        let original = rt.state.song.doc().clone();
        let row = format!("mix-send-choice-{source}-0-{last}");
        let mounted = |rt: &Runtime<Studio>| {
            rt.elements()
                .iter()
                .filter(|e| {
                    !e.exiting
                        && e.key.as_deref().is_some_and(|key| {
                            key.starts_with(&format!("mix-send-choice-{source}-0-"))
                        })
                })
                .count()
        };
        rt.frame(0.);
        rt.click(&send_target_key(source, 0));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-send-search"));
        assert_eq!(mounted(&rt), MAX_MOUNTED_ROWS);
        assert!(rt.find(&row).is_none());
        key(&mut rt, Key::PageDown);
        assert!(rt.find(&row).is_some());
        key(&mut rt, Key::PageUp);
        rt.paste(&query);
        rt.frame(0.016);
        assert_eq!(mounted(&rt), 1);
        assert!(rt.find(&row).is_some());
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(
            routing_strip(&rt.state, source).unwrap().sends[0].target,
            last
        );
        assert_eq!(rt.state.mix.chooser.ui.gesture_seq, 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(routing_strip(&rt.state, source).unwrap().sends.is_empty());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_search_escape_layers_and_reopen_retire_an_old_selection() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(1)?;
        let original = rt.state.song.doc().clone();
        let address = sends::Address::new(&routing_strip(&rt.state, source).unwrap(), 0);
        let picker = send_target_key(source, 0);
        rt.frame(0.);
        rt.click(&picker);
        rt.frame(0.016);
        let generation = rt.state.mix.chooser.generation;
        rt.paste("no such destination");
        rt.frame(0.016);
        assert!(rt.find("mix-send-no-matches").is_some());
        key(&mut rt, Key::Enter);
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.chooser.ui.pending_source.is_none());
        assert_eq!(rt.state.mix.chooser.ui.search.text, "no such destination");
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.chooser.ui.search.text.is_empty());
        assert!(rt.state.mix.popup.is_some());
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.popup.is_none());
        rt.click(&picker);
        rt.frame(0.016);
        let target = returns[1];
        rt.update(move |s, tx| chooser::choose(s, address, generation, target, tx));
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        assert!(rt.state.mix.chooser.ui.pending_source.is_some());
        assert_eq!(rt.state.mix.chooser.ui.gesture_seq, 0);
        let (x, y) = rt
            .find(&format!("mix-send-choice-{source}-0-{target}"))
            .unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(
            routing_strip(&rt.state, source).unwrap().sends[0].target,
            target
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn active_send_survives_resize_and_removal_returns_to_the_append_button() -> anyhow::Result<()>
    {
        let (mut rt, track, _) = routing_runtime(4)?;
        let target = send_target_key(track, 3);
        let before = rt.state.song.ctl.undo_stack().undo_len();
        rt.set_viewport((1100., 760.), 1.);
        rt.frame(0.);
        rt.click(&format!("mix-send-expander-{track}"));
        rt.frame(0.016);
        rt.click(&target);
        rt.frame(0.016);
        rt.set_viewport((430., 430.), 1.);
        for _ in 0..30 {
            rt.frame(0.016);
        }
        key(&mut rt, Key::Escape);
        key(&mut rt, Key::Escape);
        assert_eq!(
            bank_active_descendant(&rt).as_deref(),
            Some(target.as_str())
        );
        // Hit the actual trigger, not a clipped row under the pinned buttons.
        rt.click(&target);
        rt.frame(0.016);
        rt.click(&format!("mix-send-disconnect-{track}-3"));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(bank_active_descendant(&rt), Some(target));
        assert_eq!(rt.state.mix.control_row, MixerControlRow::SendControl);
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends.len(), 3);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 1);
        key(&mut rt, Key::Enter);
        assert_eq!(detail_text(&rt, "mix-send-connection"), "Disconnected");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Already on send 1"))
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_picker_reveals_saved_route_across_pages_and_dock_resize() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(1)?;
        // Route to the last of 20 buses: page two, outside the initial four
        // visible rows. The route must survive Enter without a new gesture.
        for return_index in 0..17 {
            let track = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
            // These edits bypass the UI loop. Drain buffered meters, then
            // wait for fresh null-engine progress before submitting more.
            wait_for_track_meter(
                &mut rt.state.song,
                track,
                &format!("send picker return {return_index}"),
            )?;
        }
        let last = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
        let strip = routing_strip(&rt.state, source).unwrap();
        let intent = strip
            .intent(Action::Send {
                index: 0,
                value: Some(SendSlot {
                    target: last,
                    ..strip.sends[0]
                }),
            })
            .unwrap();
        rt.state.song.ctl.apply_mixer_intent(intent)?;
        let original = rt.state.song.doc().clone();
        let picker = send_target_key(source, 0);
        let current = format!("mix-send-choice-{source}-0-{last}");
        let scroll = format!("mix-send-choice-scroll-{source}-0");
        let remove = format!("mix-send-disconnect-{source}-0");
        rt.frame(0.);
        rt.click(&picker);
        rt.frame(0.016);
        for size in [(430., 430.), (300., 220.), (1100., 430.)] {
            rt.set_viewport(size, 1.);
            for _ in 0..30 {
                rt.frame(0.016);
            }
            assert_eq!(focused_key(&rt).as_deref(), Some("mix-send-search"));
            let tree = rt.accessibility_json();
            assert_eq!(
                accessibility_node(&tree, "mix-send-search").unwrap()["activeDescendant"].as_str(),
                Some(current.as_str())
            );
            let elements = rt.elements();
            let rect = |key: &str| {
                elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} missing at {size:?}"))
                    .rect
            };
            let [_, y, _, height] = rect(&scroll);
            let [_, top, _, row] = rect(&current);
            assert!(
                top >= y && top + row <= y + height,
                "routed row clipped at {size:?}"
            );
            for id in [
                "mix-routing-popup",
                "mix-send-search",
                &remove,
                "mix-strip-master",
            ] {
                let [x, y, w, h] = rect(id);
                assert!(
                    x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1,
                    "{id} outside {size:?}"
                );
            }
            assert!(
                elements
                    .iter()
                    .any(|e| !e.exiting && e.text.as_deref() == Some("Routed"))
            );
        }
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(bank_active_descendant(&rt), Some(picker));
        assert_eq!(rt.state.mix.chooser.ui.gesture_seq, 0);
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_picker_gain_draft_survives_compact_resize_and_returns_to_gain() -> anyhow::Result<()> {
        let (mut rt, track, returns) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        let before = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        rt.click(&send_target_key(track, 0));
        rt.frame(0.016);
        rt.click(&format!("wui-send-{track}-gain-{}", returns[0]));
        rt.frame(0.016);
        rt.paste("+61");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        for size in [(300., 220.), (430., 430.)] {
            rt.set_viewport(size, 1.);
            rt.frame(0.016);
            assert_eq!(focused_key(&rt), Some(routing_entry_key(target)));
            assert_eq!(rt.state.mix.send_entry.ui.draft.text, "+61");
            assert_eq!(
                detail_text(&rt, "mix-send-entry-hint"),
                "Send gain must be between −60 and +6 dB"
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before);
        }
        key(&mut rt, Key::Backspace);
        key(&mut rt, Key::Enter);
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0].db, 6.);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(bank_active_descendant(&rt), Some(target.control_key()));
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt), Some(routing_entry_key(target)));
        key(&mut rt, Key::Escape);
        assert_eq!(bank_active_descendant(&rt), Some(target.control_key()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 1);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_chooser_shows_device_loss_and_blocks_feedback_before_an_intent() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(0)?;
        let bus = returns[0];
        rt.state.song.ctl.set_mix_duck(source, Some(bus), 6.)?;
        let original = rt.state.song.doc().clone();
        rt.frame(0.);
        rt.click(&send_target_key(source, 0));
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-send-connection"), "Disconnected");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Feedback cycle"))
        );
        rt.click(&format!("mix-send-choice-{source}-0-{bus}"));
        rt.frame(0.016);
        assert_eq!(
            detail_text(&rt, "mix-send-count"),
            "Feeds this track · pick another"
        );
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-send-search"));
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.chooser.ui.pending_source.is_some());
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        assert_eq!(rt.state.mix.chooser.ui.gesture_seq, 0);
        rt.update(|s, _| s.lost = true);
        rt.frame(0.016);
        assert_eq!(detail_text(&rt, "mix-send-connection"), "Audio offline");
        Ok(())
    }

    #[test]
    fn send_picker_pre_toggle_and_disconnect_write_targeted_intents() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(1)?;
        rt.frame(0.0);
        rt.click(&send_target_key(source, 0));
        rt.frame(0.016);
        assert_eq!(
            rt.state.mix.popup,
            Some(RoutingPopup::Send {
                track: source,
                index: 0
            })
        );
        assert!(rt.find("mix-routing-popup").is_some());

        rt.click(&format!("mix-send-choice-{source}-0-{}", returns[1]));
        rt.frame(0.016);
        assert!(rt.state.mix.popup.is_none());
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert_eq!(patch.sends[0].target, returns[1]);
        assert_eq!(patch.sends[0].tap, v2::Tap::PostFader);

        rt.click(&send_target_key(source, 0));
        rt.frame(0.016);
        rt.click(&format!("mix-send-tap-pre-{source}"));
        rt.frame(0.016);
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert_eq!(patch.sends[0].tap, v2::Tap::PreFader);
        assert!(
            rt.state.mix.popup.is_some(),
            "tap changes keep the picker open for further routing edits"
        );

        rt.click(&format!("mix-send-disconnect-{source}-0"));
        rt.frame(0.016);
        assert!(rt.state.mix.popup.is_none());
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert!(patch.sends.is_empty());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_picker_keeps_controls_in_bounds_and_keyboard_selection_at_both_heights()
    -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        for (w, h) in [(1100., 430.), (1920., 1080.)] {
            let (mut rt, source, returns) = routing_runtime_at(&path, 1, (w, h))?;
            let before = rt.state.song.ctl.undo_stack().undo_len();
            let picker = send_target_key(source, 0);
            let remove = format!("mix-send-disconnect-{source}-0");
            rt.frame(0.);
            rt.click(&picker);
            rt.frame(0.016);
            assert_eq!(focused_key(&rt).as_deref(), Some("mix-send-search"));
            let elements = rt.elements();
            let rect = |key: &str| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
                    .unwrap_or_else(|| panic!("missing {key} at {w}×{h}"))
                    .rect
            };
            let [x, y, width, height] = rect("mix-routing-popup");
            assert!(x >= 0. && y >= 0. && x + width <= w && y + height <= h);
            for key in [
                format!("mix-send-tap-pre-{source}"),
                format!("wui-send-{source}-gain-{}", returns[0]),
                "mix-send-search".into(),
                format!("mix-send-choice-{source}-0-{}", returns[1]),
                remove.clone(),
            ] {
                let [left, top, cw, ch] = rect(&key);
                assert!(
                    cw > 0.
                        && ch > 0.
                        && left >= x
                        && top >= y
                        && left + cw <= x + width
                        && top + ch <= y + height,
                    "{key} must fit the picker at {w}×{h}"
                );
            }
            key(&mut rt, Key::Down);
            key(&mut rt, Key::Enter);
            assert_eq!(
                routing_strip(&rt.state, source).unwrap().sends[0].target,
                returns[1]
            );
            assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
            rt.click(&picker);
            rt.frame(0.016);
            rt.click(&remove);
            rt.frame(0.016);
            assert!(routing_strip(&rt.state, source).unwrap().sends.is_empty());
            assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 2);
        }
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn mounted_send_strip_edits_undo_redo_and_reopen() -> anyhow::Result<()> {
        // Save As publishes a new sibling so that relative media paths stay
        // valid. Keep the source and its audio in the same private fixture.
        struct Folder(std::path::PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("mixer-sends-{}", rizz_core::ProjectId::new()));
        std::fs::create_dir(&dir)?;
        let dir = Folder(dir);
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
        for file in [
            "Afterglow.rizz.json",
            "break.wav",
            "sub.wav",
            "chords.wav",
            "glass.wav",
        ] {
            std::fs::copy(example.join(file), dir.0.join(file))?;
        }
        let (mut rt, source, returns) =
            routing_runtime_at(&dir.0.join("Afterglow.rizz.json"), 1, (1100., 430.))?;
        let destination = returns[1];
        let gain = format!("wui-send-{source}-gain-{destination}");
        let picker = send_target_key(source, 0);
        let before = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        for button in [
            picker.clone(),
            format!("mix-send-choice-{source}-0-{destination}"),
            picker.clone(),
            format!("mix-send-tap-pre-{source}"),
            format!("{gain}-up"),
            gain,
        ] {
            assert!(rt.find(&button).is_some(), "missing {button}");
            rt.click(&button);
            rt.frame(0.016);
        }
        let read = |s: &Studio| {
            v2::Patch::read(s.song.doc().track(source).unwrap())
                .unwrap()
                .sends
        };
        assert_eq!(read(&rt.state)[0].db, -11.5);
        assert!(rt.state.mix.routing_entry.is_some());
        rt.paste("+3.25 dB");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        let expected = v2::Send {
            target: destination,
            tap: v2::Tap::PreFader,
            db: 3.25,
        };
        assert_eq!(read(&rt.state), [expected]);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 4);
        rt.click(&picker);
        rt.frame(0.016);
        rt.click(&format!("mix-send-disconnect-{source}-0"));
        rt.frame(0.016);
        assert!(read(&rt.state).is_empty());
        assert_eq!(rt.state.mix.sends.ui.gesture_seq, 4);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 5);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        let row = format!("wui-send-{source}-row-{destination}");
        assert!(rt.find(&row).is_none());
        // Direct controller mutation bypasses the host event that requests a
        // redraw. Feed the history change through a Rune update transaction.
        rt.update(|s, tx| {
            assert!(s.song.ctl.undo().unwrap());
            tx.instant();
        });
        rt.frame(0.016);
        assert_eq!(read(&rt.state), [expected]);
        assert!(rt.find(&row).is_some());
        rt.update(|s, tx| {
            assert!(s.song.ctl.redo().unwrap());
            tx.instant();
        });
        rt.frame(0.016);
        assert!(read(&rt.state).is_empty());
        assert!(rt.find(&row).is_none());
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(read(&rt.state), [expected]);
        let path = dir.0.join("Saved.rizz");
        rt.state.song.ctl.save_as(&path)?;
        drop(rt);
        let song = crate::score::Score::load(&path, true)?;
        let mut reopened = Runtime::new(
            Studio::new(song),
            test_view,
            (1100., 430.),
            Env::new(true, 1.),
        );
        reopened.frame(0.);
        assert_eq!(read(&reopened.state), [expected]);
        reopened.click(&picker);
        reopened.frame(0.016);
        assert!(
            reopened
                .find(&format!("wui-send-{source}-gain-{destination}"))
                .is_some()
        );
        drop(reopened);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn held_send_removal_cannot_follow_a_shifted_row() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(2)?;
        rt.frame(0.);
        rt.click(&send_target_key(source, 0));
        rt.frame(0.016);
        let (x, y) = rt.find(&format!("mix-send-disconnect-{source}-0")).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        let strip = routing_strip(&rt.state, source).unwrap();
        let remove = strip
            .intent(Action::Send {
                index: 0,
                value: None,
            })
            .unwrap();
        rt.state.song.ctl.apply_mixer_intent(remove)?;
        let changed = rt.state.song.doc().clone();
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
        let strip = routing_strip(&rt.state, source).unwrap();
        assert_eq!(strip.sends.len(), 1);
        assert_eq!(strip.sends[0].target, returns[1]);
        Ok(())
    }

    #[test]
    fn send_entry_rejects_an_undo_returning_to_the_same_snapshot() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(1)?;
        rt.frame(0.);
        let target = RoutingTarget::SendLevel {
            track: source,
            index: 0,
        };
        rt.click(&target.control_key());
        key(&mut rt, Key::Enter);
        rt.paste("-3.5 dB");
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        rt.state
            .song
            .ctl
            .set_mute(source, !before.track(source).unwrap().mute())?;
        assert!(rt.state.song.ctl.undo()?);
        key(&mut rt, Key::Enter);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.notice, sends::STALE);
        assert!(rt.state.song.ctl.redo()?);
        Ok(())
    }

    #[test]
    fn group_children_follow_parent_and_fold_by_identity() -> anyhow::Result<()> {
        let (mut rt, originals, group, empty) = grouped_runtime()?;
        let doc_tracks = rt.state.song.doc().tracks();
        let positions = |id: TrackId| {
            doc_tracks
                .iter()
                .position(|track| track.id() == id)
                .unwrap()
        };
        let (channels, returns) = arrange_mixer_channels(doc_tracks, &HashSet::new());
        assert_eq!(
            channels,
            vec![
                positions(originals[2]),
                positions(originals[3]),
                positions(group),
                positions(originals[0]),
                positions(originals[1]),
            ]
        );
        assert_eq!(returns, vec![positions(empty)]);

        rt.frame(0.0);
        assert!(rt.find(&format!("mix-strip-{group}")).is_some());
        assert!(rt.find(&format!("mix-strip-{}", originals[0])).is_some());
        rt.click(&format!("mix-group-fold-{group}"));
        rt.frame(0.016);
        assert!(rt.state.mix.folded_groups.contains(&group));
        assert!(rt.find(&format!("mix-strip-{}", originals[0])).is_none());
        assert!(rt.find(&format!("mix-strip-{}", originals[1])).is_none());
        assert!(rt.find(&format!("mix-strip-{empty}")).is_some());

        rt.click(&format!("mix-group-fold-{group}"));
        rt.frame(0.016);
        assert!(!rt.state.mix.folded_groups.contains(&group));
        assert!(rt.find(&format!("mix-strip-{}", originals[0])).is_some());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn navigator_folds_real_groups_and_reaches_both_pinned_kinds() -> anyhow::Result<()> {
        let (mut rt, originals, group, bus) = grouped_runtime()?;
        let before = rt.state.song.doc().clone();
        rt.frame(0.);
        assert!(rt.find("mix-navigator").is_none());
        rt.click(&format!("mix-select-{}", originals[0]));
        rt.frame(0.016);
        key(&mut rt, Key::Text("b".into()));
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-navigator"));
        key(&mut rt, Key::Up);
        assert_eq!(
            bank_active_descendant(&rt),
            Some(format!("mix-select-{}", originals[0]))
        );
        key(&mut rt, Key::Left);
        assert!(rt.state.mix.folded_groups.contains(&group));
        assert_eq!(
            bank_active_descendant(&rt),
            Some(format!("mix-select-{group}"))
        );
        assert_eq!(before.tracks()[rt.state.track].id(), originals[0]);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("+ 2 hidden"))
        );
        for id in &originals[..2] {
            assert!(rt.find(&format!("mix-nav-row-{id}")).is_none());
            assert!(rt.find(&format!("mix-strip-{id}")).is_none());
        }
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(
            bank_active_descendant(&rt),
            Some(format!("mix-select-{bus}"))
        );
        assert_eq!(before.tracks()[rt.state.track].id(), bus);
        rt.click("mix-nav-open");
        rt.frame(0.016);
        rt.click(&format!("mix-nav-fold-{group}"));
        rt.frame(0.016);
        assert!(!rt.state.mix.folded_groups.contains(&group));
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-navigator"));
        for id in &originals[..2] {
            assert!(rt.find(&format!("mix-nav-row-{id}")).is_some());
        }
        // Also exercise a press held across a frame in the pinned section.
        let (x, y) = rt.find("mix-nav-select-master").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-navigator"));
        assert_eq!(
            bank_active_descendant(&rt),
            Some(format!("mix-select-{bus}"))
        );
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(
            bank_active_descendant(&rt).as_deref(),
            Some("mix-volume-master")
        );
        assert_eq!(before.tracks()[rt.state.track].id(), bus);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn navigator_reveals_unmounted_strip_and_escape_preserves_bank_cursor() -> anyhow::Result<()> {
        let mut rt = narrow_scroll_runtime()?;
        let last = rt.state.song.doc().tracks().last().unwrap().id();
        let strip = format!("mix-strip-{last}");
        rt.frame(0.);
        assert!(rt.find(&strip).is_none());
        rt.click("mix-nav-open");
        rt.frame(0.016);
        key(&mut rt, Key::End);
        key(&mut rt, Key::Up);
        key(&mut rt, Key::Enter);
        assert!(rt.find(&strip).is_some());
        assert_eq!(
            bank_active_descendant(&rt),
            Some(format!("mix-select-{last}"))
        );
        assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), last);
        key(&mut rt, Key::Text("b".into()));
        key(&mut rt, Key::Home);
        key(&mut rt, Key::Escape);
        assert!(rt.find("mix-navigator").is_none());
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(
            bank_active_descendant(&rt),
            Some(format!("mix-select-{last}"))
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_navigator_fits_and_drops_stale_projection() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = super::super::score::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut rune::Cx<Studio>| view(s, 320., 132.),
            (320., 132.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("mix-nav-open");
        rt.frame(0.016);
        let elements = rt.elements();
        for name in ["mix-navigator", "mix-nav-channels", "mix-nav-pinned"] {
            let [x, y, w, h] = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(name))
                .unwrap()
                .rect;
            assert!(x >= 0. && y >= 0. && x + w <= 320.5 && y + h <= 132.5 && h >= 24.);
        }
        // This mount has no Studio poll. Deliver the edit through Rune so
        // the next frame actually asks the mixer for a fresh projection.
        rt.update(|s, _| {
            s.song.ctl.add_track("Changed while browsing").unwrap();
        });
        rt.frame(0.016);
        assert!(rt.find("mix-navigator").is_none());

        // Reopen against the new bank. Undo within one turn restores the
        // same document Arc but must not revive a stale navigator revision.
        rt.click("mix-nav-open");
        assert!(rt.find("mix-navigator").is_some());
        let before = rt.state.song.doc().clone();
        rt.update(|s, _| {
            s.song.ctl.add_track("Transient").unwrap();
            assert!(s.song.ctl.undo().unwrap());
        });
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.find("mix-navigator").is_none());
        Ok(())
    }

    #[test]
    fn add_return_menu_creates_wet_modern_return_in_right_bank() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let before_count = rt.state.song.doc().tracks().len();
        let before_undo = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("mix-add-return");
        rt.frame(0.016);
        assert_eq!(rt.state.mix.popup, Some(RoutingPopup::AddReturn));
        rt.click("mix-add-return-reverb");
        rt.frame(0.016);
        assert_eq!(rt.state.mix.popup, None);
        assert_eq!(rt.state.song.doc().tracks().len(), before_count + 1);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_undo + 1);
        let track = rt.state.song.doc().tracks().last().unwrap();
        let patch = v2::Patch::read(track).unwrap();
        assert_eq!(patch.role, v2::Role::Return);
        assert_eq!(track.devices().len(), 1);
        assert_eq!(track.devices()[0].params().get("mix"), Some(100.0));
        assert!(rt.find(&format!("mix-strip-{}", track.id())).is_some());
        Ok(())
    }

    #[test]
    fn bus_bank_is_right_pinned_and_scrolls_independently() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(3)?;
        rt.frame(0.0);
        let first_channel = rt.find(&format!("mix-strip-{source}")).unwrap();
        let first_bus = rt.find(&format!("mix-strip-{}", returns[0])).unwrap();
        let master = rt.find("mix-strip-master").unwrap();
        assert!(
            first_channel.0 < first_bus.0 && first_bus.0 < master.0,
            "bus strips must sit in the pinned bank between channels and master: channel={first_channel:?}, bus={first_bus:?}, master={master:?}"
        );
        for id in &returns {
            assert!(
                rt.find(&format!("mix-strip-{id}")).is_some(),
                "bus strip {id} was not projected into the right bank"
            );
        }

        let bank = rt.find("mix-bus-bank").unwrap();
        rt.wheel_xy(bank.0 + 12.0, bank.1 + 12.0, -160.0, 0.0);
        rt.frame(0.016);
        let first_bus_after = rt.find(&format!("mix-strip-{}", returns[0])).unwrap();
        let first_channel_after = rt.find(&format!("mix-strip-{source}")).unwrap();
        assert_ne!(
            first_bus_after.0, first_bus.0,
            "horizontal wheel did not scroll the overflowing bus bank"
        );
        assert_eq!(
            first_channel_after.0, first_channel.0,
            "scrolling the bus bank must not scroll the channel bank"
        );
        Ok(())
    }

    #[test]
    fn send_level_drag_is_local_until_one_release_commit() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(1)?;
        rt.frame(0.0);
        let key = RoutingTarget::SendLevel {
            track: source,
            index: 0,
        }
        .control_key();
        let before_doc = rt.state.song.doc().clone();
        let before_undo = rt.state.song.ctl.undo_stack().undo_len();
        let (x, y) = rt.find(&key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 24.0);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before_doc));
        assert!(
            rt.state
                .mix
                .routing_controls
                .borrow()
                .get(&RoutingTarget::SendLevel {
                    track: source,
                    index: 0,
                })
                .is_some_and(Control::active)
        );
        rt.pointer_up(x, y + 24.0);
        rt.frame(0.016);
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert_ne!(patch.sends[0].db, -12.0);
        assert!((-60.0..=6.0).contains(&patch.sends[0].db));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_undo + 1);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[derive(Clone, Copy)]
    enum LiveSendEdit {
        Gain,
        Tap,
        Retarget,
    }

    #[cfg(feature = "workspace-experimental")]
    fn open_send_exact_draft(rt: &mut Runtime<Studio>, track: TrackId) -> RoutingTarget {
        let target = RoutingTarget::SendLevel { track, index: 0 };
        rt.frame(0.);
        rt.click(&target.control_key());
        key(rt, Key::Enter);
        assert_eq!(focused_key(rt), Some(routing_entry_key(target)));
        rt.paste("2.5");
        rt.frame(0.016);
        assert_eq!(rt.state.mix.send_entry.ui.draft.text, "2.5");
        target
    }

    #[cfg(feature = "workspace-experimental")]
    fn apply_send_slot(
        rt: &mut Runtime<Studio>,
        track: TrackId,
        index: usize,
        slot: SendSlot,
    ) -> anyhow::Result<()> {
        let strips = rt.state.song.ctl.mixer_strips();
        let owner = strips
            .iter()
            .find(|strip| strip.track == track)
            .expect("source projection");
        let intent = owner
            .intent(Action::Send {
                index,
                value: Some(slot),
            })
            .expect("send mutation intent");
        rt.state.song.ctl.apply_mixer_intent(intent)
    }

    #[cfg(feature = "workspace-experimental")]
    fn send_exact_entry_rejects_live_edit(
        edit: LiveSendEdit,
        after_poll: bool,
    ) -> anyhow::Result<()> {
        let (mut rt, track, returns) = routing_runtime(2)?;
        open_send_exact_draft(&mut rt, track);
        let original = routing_strip(&rt.state, track).unwrap().sends[0];
        let mut changed = original;
        match edit {
            LiveSendEdit::Gain => changed.db = -6.0,
            LiveSendEdit::Tap => changed.pre = !changed.pre,
            LiveSendEdit::Retarget => changed.target = returns[2],
        }
        assert_ne!(changed, original);
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        apply_send_slot(&mut rt, track, 0, changed)?;
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        if after_poll {
            rt.update(|s, tx| {
                let _ = poll(s, tx);
            });
            rt.frame(0.016);
        } else {
            key(&mut rt, Key::Enter);
        }
        assert!(rt.state.mix.routing_entry.is_none());
        assert!(!rt.state.mix.send_entry.ui.active);
        assert_eq!(rt.state.notice, sends::STALE);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0], changed);
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            depth + 1,
            "a stale draft must be discarded without overwriting the live edit"
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rejects_live_gain_before_submit() -> anyhow::Result<()> {
        send_exact_entry_rejects_live_edit(LiveSendEdit::Gain, false)
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rejects_live_gain_on_poll() -> anyhow::Result<()> {
        send_exact_entry_rejects_live_edit(LiveSendEdit::Gain, true)
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rejects_live_tap_before_submit() -> anyhow::Result<()> {
        send_exact_entry_rejects_live_edit(LiveSendEdit::Tap, false)
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rejects_live_tap_on_poll() -> anyhow::Result<()> {
        send_exact_entry_rejects_live_edit(LiveSendEdit::Tap, true)
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rejects_retarget_before_submit_and_on_poll() -> anyhow::Result<()> {
        send_exact_entry_rejects_live_edit(LiveSendEdit::Retarget, false)?;
        send_exact_entry_rejects_live_edit(LiveSendEdit::Retarget, true)
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn compact_peak_summary_and_send_exact_entry_reject_live_gain_together() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        open_send_exact_draft(&mut rt, track);
        let mut frame = master_overload();
        frame.tracks.insert(
            track,
            MeterFrame {
                target: MeterTarget::Track(track),
                peak_l: 0.5,
                peak_r: 0.25,
                rms_l: 0.1,
                rms_r: 0.1,
            },
        );
        rt.state.frame = Some(frame);
        rt.set_viewport((1100., 220.), 1.);
        rt.frame(0.016);
        assert!(
            rt.find(&format!("mix-peak-{track}")).is_none(),
            "the cramped tier must replace its hidden peak row with the compact header"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|element| element.text.as_deref() == Some("PK -6")),
            "the compact header must carry the measured peak"
        );
        assert!(
            rt.state.mix.routing_entry.is_some() && rt.state.mix.send_entry.ui.active,
            "compacting the mixer must not discard the typed send draft"
        );
        assert_eq!(rt.state.mix.send_entry.ui.draft.text, "2.5");

        let original = routing_strip(&rt.state, track).unwrap().sends[0];
        let mut changed = original;
        changed.db = -6.0;
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        apply_send_slot(&mut rt, track, 0, changed)?;
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.routing_entry.is_none());
        assert!(!rt.state.mix.send_entry.ui.active);
        assert_eq!(rt.state.notice, sends::STALE);
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0], changed);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(
            rt.elements()
                .iter()
                .any(|element| element.text.as_deref() == Some("PK -6")),
            "the compact meter summary must remain mounted after the stale draft closes"
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_follows_track_reorder_to_the_original_send() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let displaced = rt.state.song.doc().tracks()[1].id();
        let destination = routing_strip(&rt.state, track).unwrap().sends[0].target;
        open_send_exact_draft(&mut rt, track);
        rt.state.song.ctl.reorder_track(track, 1)?;
        assert_eq!(rt.state.song.doc().tracks()[0].id(), displaced);
        assert_eq!(rt.state.song.doc().tracks()[1].id(), track);
        rt.update(|s, tx| {
            let _ = poll(s, tx);
        });
        rt.frame(0.016);
        assert!(
            rt.state.mix.routing_entry.is_some() && rt.state.mix.send_entry.ui.active,
            "an ordinary reorder must rebind the entry to the same source TrackId"
        );
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.routing_entry.is_none());
        let strip = routing_strip(&rt.state, track).unwrap();
        assert_eq!(strip.sends[0].target, destination);
        assert_eq!(strip.sends[0].db, 2.5);
        assert!(
            routing_strip(&rt.state, displaced)
                .unwrap()
                .sends
                .is_empty(),
            "the track moved into the original position must not receive the send edit"
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rebinds_unrelated_document_edit() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        rt.frame(0.);
        rt.click(&target.control_key());
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt), Some(routing_entry_key(target)));
        rt.paste("2.5");
        rt.frame(0.016);
        assert_eq!(rt.state.mix.send_entry.ui.draft.text, "2.5");
        let revision = rt.state.song.ctl.document_revision();
        rt.update(|s, _| {
            s.song
                .ctl
                .set_tempo(s.song.doc().tempo().get() + 1.)
                .unwrap();
        });
        assert_ne!(rt.state.song.ctl.document_revision(), revision);
        rt.update(|s, tx| {
            poll(s, tx);
        });
        rt.frame(0.016);
        assert!(rt.state.mix.routing_entry.is_some());
        assert!(rt.state.mix.send_entry.ui.active);
        assert_eq!(rt.state.mix.send_entry.ui.draft.text, "2.5");
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.routing_entry.is_none());
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0].db, 2.5);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rejects_removed_send() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        rt.frame(0.);
        rt.click(&target.control_key());
        key(&mut rt, Key::Enter);
        rt.paste("2.5");
        rt.frame(0.016);
        let strips = rt.state.song.ctl.mixer_strips();
        let owner = strips
            .iter()
            .find(|strip| strip.track == track)
            .expect("source projection");
        let remove = owner
            .intent(Action::Send {
                index: 0,
                value: None,
            })
            .expect("fixture remove intent");
        rt.state.song.ctl.apply_mixer_intent(remove)?;
        rt.update(|s, tx| {
            poll(s, tx);
        });
        rt.frame(0.016);
        assert!(rt.state.mix.routing_entry.is_none());
        assert!(!rt.state.mix.send_entry.ui.active);
        assert_eq!(rt.state.notice, sends::STALE);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_exact_entry_rejects_undo_aba_even_when_document_pointer_returns() -> anyhow::Result<()>
    {
        let (mut rt, track, _) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        rt.frame(0.);
        rt.click(&target.control_key());
        key(&mut rt, Key::Enter);
        rt.paste("2.5");
        rt.frame(0.016);
        rt.update(|s, _| {
            s.song
                .ctl
                .set_tempo(s.song.doc().tempo().get() + 1.)
                .unwrap();
            assert!(s.song.ctl.undo().unwrap());
        });
        rt.update(|s, tx| {
            poll(s, tx);
        });
        rt.frame(0.016);
        assert!(rt.state.mix.routing_entry.is_none());
        assert!(!rt.state.mix.send_entry.ui.active);
        assert_eq!(rt.state.notice, sends::STALE);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn keyboard_send_entry_retains_bad_gain_and_returns_focus_to_the_bank() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        let original = rt.state.song.doc().clone();
        let before = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        rt.click(&format!("mix-select-{track}"));
        rt.frame(0.016);
        // Navigate to Solo, then down into the second column of send 1.
        for k in [Key::Down, Key::Down, Key::Right, Key::Down] {
            key(&mut rt, k);
        }
        assert_eq!(bank_active_descendant(&rt), Some(target.control_key()));
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt), Some(routing_entry_key(target)));
        let seed = rt.state.mix.send_entry.ui.draft.text.clone();
        assert_eq!(seed, "-12");
        rt.paste("+6.01 dB");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        let state = &rt.state.mix.send_entry;
        assert_eq!(state.ui.draft.text, "+6.01 dB");
        assert!(state.ui.active);
        assert!(
            state
                .model
                .as_ref()
                .unwrap()
                .parse_error
                .as_deref()
                .unwrap()
                .contains("+6 dB")
        );
        assert_eq!(focused_key(&rt), Some(routing_entry_key(target)));
        key(&mut rt, Key::Escape);
        assert_eq!(rt.state.mix.send_entry.ui.draft.text, seed);
        assert!(!rt.state.mix.send_entry.ui.active);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        key(&mut rt, Key::Enter);
        rt.paste("−3.125 dB");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(bank_active_descendant(&rt), Some(target.control_key()));
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0].db, -3.125);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 1);
        assert_eq!(rt.state.mix.sends.ui.gesture_seq, 1);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn send_gain_rejection_survives_caret_motion_until_corrected_in_place() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        let before = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        rt.click(&target.control_key());
        key(&mut rt, Key::Enter);
        rt.paste("+61");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        let message = "Send gain must be between −60 and +6 dB";
        for k in [Key::Left, Key::Right] {
            key(&mut rt, k);
            assert_eq!(focused_key(&rt), Some(routing_entry_key(target)));
            assert_eq!(
                rt.state
                    .mix
                    .send_entry
                    .model
                    .as_ref()
                    .unwrap()
                    .parse_error
                    .as_deref(),
                Some(message)
            );
            assert_eq!(rt.state.notice, message);
        }
        key(&mut rt, Key::Backspace);
        let state = &rt.state.mix.send_entry;
        assert_eq!(state.ui.draft.text, "+6");
        assert!(state.model.as_ref().unwrap().parse_error.is_none());
        assert!(rt.state.notice.is_empty());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before);
        key(&mut rt, Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0].db, 6.);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0].db, -12.);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn delayed_submit_and_blur_cannot_consume_a_reopened_send_draft() -> anyhow::Result<()> {
        let (mut rt, track, _) = routing_runtime(1)?;
        let target = RoutingTarget::SendLevel { track, index: 0 };
        let original = rt.state.song.doc().clone();
        rt.frame(0.);
        rt.click(&target.control_key());
        key(&mut rt, Key::Enter);
        let old = rt.state.mix.send_entry.ui.session_seq;
        key(&mut rt, Key::Escape);
        key(&mut rt, Key::Enter);
        rt.paste("-7.25 dB");
        rt.frame(0.016);
        assert_ne!(old, rt.state.mix.send_entry.ui.session_seq);
        let gestures = rt.state.mix.send_entry.ui.gesture_seq;
        // Replay callbacks captured by the previous mount at the same revision.
        rt.update(move |s, tx| {
            for how in [
                send_entry::Finish::Submit,
                send_entry::Finish::Blur,
                send_entry::Finish::Escape,
            ] {
                send_entry::finish(s, target, old, how, tx);
            }
        });
        rt.frame(0.016);
        assert_eq!(rt.state.mix.send_entry.ui.gesture_seq, gestures);
        assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-7.25 dB");
        assert_eq!(focused_key(&rt), Some(routing_entry_key(target)));
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        key(&mut rt, Key::Enter);
        assert_eq!(routing_strip(&rt.state, track).unwrap().sends[0].db, -7.25);
        Ok(())
    }

    #[test]
    fn send_level_exact_entry_commits_within_v2_range() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(1)?;
        rt.frame(0.0);
        let target = RoutingTarget::SendLevel {
            track: source,
            index: 0,
        };
        rt.click(&target.control_key());
        key(&mut rt, Key::Enter);
        assert!(
            rt.state
                .mix
                .routing_entry
                .as_ref()
                .is_some_and(|entry| entry.target == target)
        );
        rt.paste("3.5 dB");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        assert!(
            rt.state.mix.routing_entry.is_none(),
            "entry remained open: {:?}",
            rt.state
                .mix
                .routing_entry
                .as_ref()
                .map(|entry| (entry.error, entry.edit.text.clone()))
        );
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert_eq!(patch.sends[0].db, 3.5);
        Ok(())
    }

    #[test]
    fn duck_amount_exact_entry_returns_focus_to_the_amount_slider() -> anyhow::Result<()> {
        // Linux review repro: closing the duck amount exact entry — Escape or
        // Enter alike — put keyboard focus on the mix-bank composite underneath
        // the still-open popup. The amount slider is a standalone focusable
        // control inside the duck popup; focus must return to it.
        let (mut rt, source, _) = routing_runtime(1)?;
        rt.frame(0.0);
        rt.click(&duck_row_key(source));
        rt.frame(0.016);
        assert_eq!(
            rt.state.mix.popup,
            Some(RoutingPopup::Duck { track: source })
        );
        let target = RoutingTarget::DuckAmount(source);
        let slider_key = target.control_key();

        // Escape path: the draft discards, focus returns to the slider.
        rt.click(&slider_key);
        key(&mut rt, Key::Enter);
        assert!(
            rt.state
                .mix
                .routing_entry
                .as_ref()
                .is_some_and(|entry| entry.target == target),
            "Enter on the duck amount control must open exact entry"
        );
        rt.paste("4 dB");
        rt.frame(0.016);
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.routing_entry.is_none());
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some(slider_key.as_str()),
            "Escape must return focus to the amount slider, not the bank underneath"
        );
        assert_eq!(
            rt.state.mix.popup,
            Some(RoutingPopup::Duck { track: source }),
            "the duck popup stays open through exact entry"
        );

        // Enter path: the value commits once, focus returns to the slider.
        rt.click(&slider_key);
        key(&mut rt, Key::Enter);
        rt.paste("7.5 dB");
        rt.frame(0.016);
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.routing_entry.is_none());
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before + 1,
            "the exact entry commits exactly one edit"
        );
        assert_eq!(
            focused_key(&rt).as_deref(),
            Some(slider_key.as_str()),
            "Enter must return focus to the amount slider, not the bank underneath"
        );
        Ok(())
    }

    #[test]
    fn duck_popup_couples_new_trigger_and_commits_whole_detector_once() -> anyhow::Result<()> {
        let (mut rt, source, returns) = routing_runtime(1)?;
        let detector = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("mix-duck-detector-status"))
                .and_then(|e| e.text)
                .unwrap()
        };
        rt.frame(0.0);
        rt.click(&duck_row_key(source));
        rt.frame(0.016);
        assert_eq!(detector(&rt), "Source · Detector off");
        assert_eq!(
            rt.state.mix.popup,
            Some(RoutingPopup::Duck { track: source })
        );
        assert!(rt.find("mix-routing-popup").is_some());
        assert!(
            rt.find(&format!("mix-duck-source-{source}-{source}"))
                .is_none()
        );
        assert!(
            rt.find(&format!("mix-duck-source-{source}-{}", returns[0]))
                .is_some()
        );

        let before_doc = rt.state.song.doc().clone();
        let before_undo = rt.state.song.ctl.undo_stack().undo_len();
        rt.click(&format!("mix-duck-muted-{source}"));
        rt.frame(0.016);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before_doc));
        assert_eq!(rt.state.mix.duck_trigger_drafts.get(&source), Some(&true));

        let trigger = rt.state.song.doc().tracks()[1].id();
        rt.click(&format!("mix-duck-source-{source}-{trigger}"));
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_undo + 1);
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert_eq!(patch.duck_from, Some(trigger));
        assert_eq!(patch.duck.key_tap, v2::Tap::PreFader);
        assert!(!rt.state.mix.duck_trigger_drafts.contains_key(&source));
        assert_eq!(detector(&rt), "Source · Detector level unavailable");

        let amount_key = RoutingTarget::DuckAmount(source).control_key();
        let before_drag_doc = rt.state.song.doc().clone();
        let before_drag_undo = rt.state.song.ctl.undo_stack().undo_len();
        let (x, y) = rt.find(&amount_key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 24.0, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before_drag_doc));
        rt.pointer_up(x + 24.0, y);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            before_drag_undo + 1,
            "one slider release is one undo step"
        );
        let patch = v2::Patch::read(rt.state.song.doc().track(source).unwrap()).unwrap();
        assert_ne!(patch.duck.amount_db, 9.0);
        assert_eq!(patch.duck_from, Some(trigger));
        assert_eq!(patch.duck.attack_ms, 6.0);
        assert_eq!(patch.duck.release_ms, 140.0);
        assert_eq!(patch.duck.key_tap, v2::Tap::PreFader);
        Ok(())
    }

    #[test]
    fn mixer_bank_is_the_only_focusable_mixer_stop() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let first = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        let focusable: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|element| {
                element.focusable
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("mix-"))
            })
            .map(|element| element.key.expect("filtered keyed element"))
            .collect();
        assert_eq!(focusable, vec!["mix-bank".to_string()]);
        let bank = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("mix-bank"))
            .expect("mixer composite");
        assert_eq!(bank.role, "grid");
        assert!(bank.label.as_deref().is_some_and(|label| !label.is_empty()));

        for key in [
            format!("mix-select-{first}"),
            format!("mix-mute-{first}"),
            format!("mix-solo-{first}"),
            format!("mix-pan-{first}"),
            format!("mix-readout-pan-{first}"),
            format!("mix-volume-{first}"),
            format!("mix-readout-volume-{first}"),
            format!("mix-peak-{first}"),
            "mix-volume-master".into(),
            "mix-readout-volume-master".into(),
            "mix-peak-master".into(),
            "mix-add-return".into(),
        ] {
            let element = rt
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key.as_str()))
                .unwrap_or_else(|| panic!("{key} remains in the tree"));
            assert!(!element.focusable, "{key} is roving content, not a stop");
        }
        Ok(())
    }

    #[test]
    fn mixer_arrows_rove_controls_and_enter_activates() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let first = rt.state.song.doc().tracks()[0].id();
        let second = rt.state.song.doc().tracks()[1].id();
        rt.frame(0.0);
        rt.click(&format!("mix-select-{first}"));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(first)));
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Select);
        assert_eq!(
            bank_active_descendant(&rt).as_deref(),
            Some(format!("mix-select-{first}").as_str())
        );

        key(&mut rt, Key::Right);
        assert_eq!(rt.state.track, 1);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(second)));
        assert_eq!(
            bank_active_descendant(&rt).as_deref(),
            Some(format!("mix-select-{second}").as_str())
        );
        key(&mut rt, Key::Down);
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Pan);
        assert_eq!(
            bank_active_descendant(&rt).as_deref(),
            Some(format!("mix-pan-{second}").as_str())
        );
        assert!(item_selected(&rt, &format!("mix-pan-{second}")));
        key(&mut rt, Key::Down);
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Switches);
        key(&mut rt, Key::Right);
        assert_eq!(rt.state.mix.control_column, 1);
        assert!(item_selected(&rt, &format!("mix-solo-{second}")));
        key(&mut rt, Key::Enter);
        assert!(rt.state.song.doc().tracks()[1].solo());
        key(&mut rt, Key::Left);
        assert_eq!(rt.state.mix.control_column, 0);
        key(&mut rt, Key::Enter);
        assert!(rt.state.song.doc().tracks()[1].mute());

        for _ in 0..12 {
            if rt.state.mix.control_row == MixerControlRow::Volume {
                break;
            }
            key(&mut rt, Key::Down);
        }
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Volume);
        let volume_before = rt.state.song.doc().tracks()[1].volume_db().get();
        key(&mut rt, Key::Up);
        assert_eq!(
            rt.state.song.doc().tracks()[1].volume_db().get(),
            volume_before
        );
        assert_ne!(rt.state.mix.control_row, MixerControlRow::Volume);
        for _ in 0..12 {
            if rt.state.mix.control_row == MixerControlRow::Volume {
                break;
            }
            key(&mut rt, Key::Down);
        }
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Volume);
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();
        key(&mut rt, Key::PageUp);
        let raised = rt.state.song.doc().tracks()[1].volume_db().get();
        assert!(raised > volume_before);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_before + 1);
        key(&mut rt, Key::PageDown);
        assert!(rt.state.song.doc().tracks()[1].volume_db().get() < raised);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_before + 2);
        key(&mut rt, Key::Enter);
        assert!(rt.state.mix.entry.as_ref().is_some_and(|entry| {
            entry.target == Target::Volume(Some(second)) && entry.error.is_none()
        }));
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.entry.is_none());
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));

        key(&mut rt, Key::End);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        key(&mut rt, Key::Home);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(first)));
        Ok(())
    }

    #[test]
    fn mixer_pointer_clicks_keep_actions_and_move_the_roving_cursor() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let first = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        rt.click(&format!("mix-mute-{first}"));
        rt.frame(0.016);
        assert!(rt.state.song.doc().tracks()[0].mute());
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(first)));
        assert_eq!(rt.state.mix.control_row, MixerControlRow::Switches);
        assert_eq!(rt.state.mix.control_column, 0);

        rt.click("mix-readout-volume-master");
        rt.frame(0.016);
        assert!(rt.state.mix.entry.as_ref().is_some_and(|entry| {
            entry.target == Target::Volume(None) && entry.error.is_none()
        }));
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        assert_eq!(rt.state.mix.control_row, MixerControlRow::VolumeReadout);
        key(&mut rt, Key::Escape);
        Ok(())
    }

    #[test]
    fn mixer_text_hotkeys_still_toggle_mute_and_solo() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let first = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        rt.click(&format!("mix-select-{first}"));
        key(&mut rt, Key::Right);
        key(&mut rt, Key::Text("m".into()));
        assert!(rt.state.song.doc().tracks()[1].mute());
        key(&mut rt, Key::Text("S".into()));
        assert!(rt.state.song.doc().tracks()[1].solo());
        Ok(())
    }

    #[test]
    fn mixer_text_hotkeys_target_the_cursor_strip_not_the_arrangement_selection()
    -> anyhow::Result<()> {
        // Linux review repro on 060a14ff: select track A in the arrangement,
        // click strip B's mute in the mixer — the cursor moves to B but the
        // arrangement selection stays on A. M/S must resolve the cursor strip:
        // B toggles, A never edits. On Master they consume without editing.
        let mut rt = studio_runtime()?;
        let a = rt.state.song.doc().tracks()[0].id();
        let b = rt.state.song.doc().tracks()[1].id();
        rt.frame(0.0);
        assert_eq!(rt.state.track, 0, "the arrangement selection starts on A");

        rt.click(&format!("mix-mute-{b}"));
        rt.frame(0.016);
        assert!(rt.state.song.doc().tracks()[1].mute(), "the click muted B");
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(b)));
        assert!(
            !rt.state.song.doc().tracks()[0].mute(),
            "A must not be muted by the click"
        );

        key(&mut rt, Key::Text("m".into()));
        assert!(
            !rt.state.song.doc().tracks()[1].mute(),
            "M must toggle the cursor strip B back off"
        );
        assert!(
            !rt.state.song.doc().tracks()[0].mute(),
            "M must never edit the arrangement-selected A"
        );
        key(&mut rt, Key::Text("s".into()));
        assert!(
            rt.state.song.doc().tracks()[1].solo(),
            "S must solo the cursor strip B"
        );
        assert!(
            !rt.state.song.doc().tracks()[0].solo(),
            "S must never edit the arrangement-selected A"
        );

        // On Master the shortcuts are consumed without editing any track.
        key(&mut rt, Key::End);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        let undos = rt.state.song.ctl.undo_stack().undo_len();
        key(&mut rt, Key::Text("m".into()));
        key(&mut rt, Key::Text("s".into()));
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undos,
            "M/S on Master must not edit tracks"
        );
        assert!(
            !rt.state.song.doc().tracks().iter().any(|t| t.mute()),
            "no track may be muted by M/S on Master"
        );
        let _ = a;
        Ok(())
    }

    #[test]
    fn mixer_enter_on_add_return_opens_its_popup() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        let first = rt.state.song.doc().tracks()[0].id();
        rt.frame(0.0);
        rt.click(&format!("mix-select-{first}"));
        rt.frame(0.016);
        key(&mut rt, Key::End);
        key(&mut rt, Key::Up);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        assert_eq!(rt.state.mix.control_row, MixerControlRow::AddReturn);
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.mix.popup, Some(RoutingPopup::AddReturn));
        assert!(rt.find("mix-routing-popup").is_some());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn mixer_i_opens_insert_picker_on_the_cursor_track_and_master_refuses() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(0)?;
        rt.frame(0.0);
        rt.click(&format!("mix-select-{source}"));
        rt.frame(0.016);
        let trigger = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("mix-add-insert"))
            .expect("+ Insert trigger");
        assert!(!trigger.focusable, "+ Insert is not a focus stop");
        let before = rt.state.song.doc().track(source).unwrap().devices().len();
        key(&mut rt, Key::Text("i".into()));
        assert!(matches!(rt.state.mix.popup, Some(RoutingPopup::Insert(_))));
        assert!(rt.find("mix-routing-popup").is_some());
        key(&mut rt, Key::Escape);
        assert!(rt.state.mix.popup.is_none());
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));
        rt.click("mix-add-insert");
        rt.frame(0.016);
        rt.click("mix-insert-filter");
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().track(source).unwrap().devices().len(),
            before + 1
        );
        key(&mut rt, Key::End);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        let undos = rt.state.song.ctl.undo_stack().undo_len();
        key(&mut rt, Key::Text("i".into()));
        assert!(
            rt.state.mix.popup.is_none(),
            "I on Master must not open the picker"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undos,
            "I on Master edits nothing"
        );
        Ok(())
    }

    #[test]
    fn mixer_roving_crosses_channel_return_and_master_strips() -> anyhow::Result<()> {
        let (mut rt, originals, _group, empty) = grouped_runtime()?;
        rt.frame(0.0);
        rt.click(&format!("mix-select-{}", originals[0]));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("mix-bank"));

        key(&mut rt, Key::End);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        key(&mut rt, Key::Left);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(empty)));
        assert_eq!(
            rt.state.song.doc().tracks()[rt.state.track].id(),
            empty,
            "moving onto a return preserves the existing track-selection behavior"
        );
        key(&mut rt, Key::Left);
        assert!(
            matches!(rt.state.mix.cursor, Some(MixerStrip::Track(id)) if id != empty),
            "the next Left moves from the right-pinned return bank back to channel strips"
        );
        key(&mut rt, Key::End);
        assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Master));
        Ok(())
    }

    #[test]
    fn narrow_duck_off_leaves_space_before_the_plus() -> anyhow::Result<()> {
        let (mut rt, source, _) = routing_runtime(0)?;
        // Exercise the 104-point minimum even when sparse strips can expand.
        rt.set_viewport((800., 430.), 1.);
        rt.frame(0.);
        let elements = rt.elements();
        let key = duck_row_key(source);
        let [x, y, w, h] = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .unwrap()
            .rect;
        assert_eq!(w, 90.);
        let label = |name: &str| {
            elements
                .iter()
                .find(|e| {
                    e.text.as_deref() == Some(name)
                        && (x..x + w).contains(&e.rect[0])
                        && (y..y + h).contains(&e.rect[1])
                })
                .unwrap()
                .rect
        };
        let off = label("Off");
        let plus = label("+");
        assert!(plus[0] - off[0] >= 32.);
        assert!(off[0] + off[2] + 4. <= plus[0]);
        assert!(plus[0] + plus[2] <= x + w);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn insert_appends_once_to_the_roving_channel_and_rejects_a_stale_picker() -> anyhow::Result<()>
    {
        let (mut rt, source, returns) = routing_runtime(0)?;
        let bus = returns[0];
        rt.state.mix.cursor = Some(MixerStrip::Track(bus));
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("mix-add-insert");
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("mix-insert-filter");
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let slots = rt.state.song.doc().track(bus).unwrap().devices();
        assert_eq!(slots.len(), 1);
        assert_eq!(
            slots[0].kind(),
            &rizz_core::DeviceKind::Builtin(rizz_core::BuiltinKind::Filter)
        );
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        let restored = rt.state.song.doc().clone();
        assert!(restored.track(bus).unwrap().devices().is_empty());
        rt.click("mix-add-insert");
        rt.frame(0.016);
        assert!(rt.find("mix-insert-filter").is_some());
        rt.state.mix.cursor = Some(MixerStrip::Track(source));
        rt.click("mix-insert-filter");
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&restored, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn focused_fader_wheel_gestures_preview_then_commit_once() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let before_doc = rt.state.song.doc().clone();
        let before = before_doc.master().volume_db().get();
        rt.click("mix-volume-master");
        let (x, y) = rt.find("mix-volume-master").unwrap();
        // Four high-resolution quarter detents. The line-to-point factor
        // depends on host settings; ticks, not scaled dy, set the amount.
        for _ in 0..4 {
            rt.wheel_event(WheelEvent::new(0., 30.).ticks(Some(0.25)).at(x, y));
        }
        rt.frame(0.016);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before_doc));
        rt.wheel_event(
            WheelEvent::new(0.0, 0.0)
                .at(x, y)
                .phase(GesturePhase::Ended),
        );
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().master().volume_db().get(), before + 0.5);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(rt.state.song.doc().master().volume_db().get(), before);
        rt.frame(0.016);
        rt.wheel_event(WheelEvent::new(0., -20.).precise(true).at(x, y));
        rt.wheel_event(WheelEvent::new(0., 0.).at(x, y).phase(GesturePhase::Ended));
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().master().volume_db().get(),
            before - 0.25
        );
        Ok(())
    }

    #[test]
    fn undo_cancels_active_preview_without_committing_late() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let id = rt.state.song.doc().tracks()[0].id();
        rt.click(&format!("mix-mute-{id}"));
        assert!(rt.state.song.doc().tracks()[0].mute());
        let volume_before = rt.state.song.doc().master().volume_db().get();
        let (x, y) = rt.find("mix-volume-master").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 32.0);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().master().volume_db().get(),
            volume_before
        );

        rt.state.run(|c| c.undo().map(|_| ()));
        assert!(!rt.state.song.doc().tracks()[0].mute());
        rt.pointer_up(x, y + 32.0);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().master().volume_db().get(),
            volume_before
        );
        assert!(
            rt.state.song.ctl.redo()?,
            "the cancelled gesture must not clear the redo branch"
        );
        Ok(())
    }

    #[test]
    fn studio_mixer_commits_once_and_cancel_preserves_redo() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = super::super::score::Score::load(&path, true)?;
        let id = song.doc().tracks()[1].id();
        let mut rt = Runtime::new(
            Studio::new(song),
            |s, _| view(s, 1100., 430.),
            (1100., 430.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click(&format!("mix-select-{id}"));
        assert_eq!(rt.state.track, 1);
        rt.click(&format!("mix-mute-{id}"));
        rt.click(&format!("mix-solo-{id}"));
        let before = rt.state.song.doc().clone();
        assert!(before.tracks()[1].mute() && before.tracks()[1].solo());
        let (x, y) = rt.find("mix-volume-master").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 40.);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        rt.pointer_up(x, y + 60.);
        rt.frame(0.016);
        assert!(rt.state.song.doc().master().volume_db().get() < 0.);
        assert!(rt.state.song.ctl.undo()?);
        let (x, y) = rt.find(&format!("mix-pan-{id}")).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + 24., y);
        rt.frame(0.016);
        assert!(
            rt.state
                .mix
                .controls
                .borrow()
                .get(&Target::Pan(id))
                .is_some_and(Control::active)
        );
        rt.key(KeyEvent::from(Key::Escape));
        rt.pointer_up(x + 24., y);
        rt.frame(0.016);
        assert!(
            !rt.state
                .mix
                .controls
                .borrow()
                .get(&Target::Pan(id))
                .is_some_and(Control::active)
        );
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        assert!(rt.state.song.ctl.redo()?);
        Ok(())
    }
}
