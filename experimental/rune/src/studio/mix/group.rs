//! Explicit group edits. Marks have no effect on the bank's single active
//! descendant or on the ordinary per-strip controls.
use super::*;

#[cfg(test)]
#[path = "group_tests.rs"]
mod tests;

const GAIN: &str = "mix-group-db";
const PAN: &str = "mix-group-pan";

#[derive(Default)]
pub(super) struct State {
    selection: Option<Selection>,
    generation: u64,
    editing: bool,
    drafts: [TextEdit; 2],
    absolute: [bool; 2],
    switches: [Option<bool>; 2],
    outputs: Vec<OutputChoice>,
    output: usize,
    stats: Stats,
    retired: TextEdit,
    error: Option<String>,
    #[cfg(feature = "workspace-experimental")]
    summary: rune::RetainedRegion,
    #[cfg(feature = "workspace-experimental")]
    matrix: rune::RetainedRegion,
}

struct OutputChoice {
    target: Option<MixerStrip>,
    label: String,
    // A dangling route on Keep is advisory; an incompatible new bus blocks Apply.
    reason: Option<String>,
}

// Captured once when opening the editor, from the guarded selection only.
#[derive(Default)]
struct Stats {
    finite_db: Option<(f32, f32)>,
    silent: usize,
    pan: (f32, f32),
    enabled: [usize; 2],
}

impl Stats {
    fn read(group: &Selection) -> Self {
        let mut stats = Self {
            pan: (1., -1.),
            ..Default::default()
        };
        for track in group
            .snapshot
            .tracks()
            .iter()
            .filter(|t| group.tracks.contains(&t.id()))
        {
            let db = track.volume_db().get();
            if db.is_finite() {
                let (min, max) = stats.finite_db.get_or_insert((db, db));
                *min = min.min(db);
                *max = max.max(db);
            } else {
                stats.silent += 1;
            }
            stats.pan.0 = stats.pan.0.min(track.pan());
            stats.pan.1 = stats.pan.1.max(track.pan());
            stats.enabled[0] += usize::from(track.mute());
            stats.enabled[1] += usize::from(track.solo());
        }
        stats
    }

    fn gain_limits(&self, absolute: bool) -> Option<(f32, f32)> {
        let (quiet, loud) = if absolute { (0., 0.) } else { self.finite_db? };
        Some((
            rizz_engine::VOLUME_FLOOR_DB - quiet,
            Parameter::Volume.bounds().1 - loud,
        ))
    }

    fn ranges(&self, [gain, pan]: [bool; 2]) -> String {
        let db = match self.gain_limits(gain) {
            Some((lo, hi)) => format!("{}{lo:+.2}…{hi:+.2} dB", if gain { "−∞ or " } else { "" }),
            None => "silent · use Absolute".into(),
        };
        let (lo, hi) = if pan {
            (-100., 100.)
        } else {
            ((-1. - self.pan.0) * 100., (1. - self.pan.1) * 100.)
        };
        let mut ranges = format!("Gain {db} · Pan {lo:+.2}…{hi:+.2}%");
        if !gain && self.silent > 0 && self.finite_db.is_some() {
            ranges.push_str(" · −∞ stays silent");
        }
        ranges
    }
}

struct Selection {
    session: rizz_core::ProjectId,
    snapshot: Arc<rizz_core::Document>,
    revision: u64,
    folded: HashSet<TrackId>,
    tracks: HashSet<TrackId>,
    anchor: Option<TrackId>,
}

impl Selection {
    fn current(&self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && Arc::ptr_eq(&self.snapshot, s.song.doc())
            && self.folded == s.mix.folded_groups
    }
}

fn selection(s: &Studio) -> Option<&Selection> {
    s.mix
        .group
        .selection
        .as_ref()
        .filter(|group| group.current(s))
}

pub(super) fn count(s: &Studio) -> usize {
    selection(s).map_or(0, |group| group.tracks.len())
}

fn marked(s: &Studio, id: TrackId) -> bool {
    selection(s).is_some_and(|group| group.tracks.contains(&id))
}

pub(super) fn select_label(s: &Studio, track: &Track) -> String {
    let status = if selection(s).is_some_and(|group| group.anchor == Some(track.id())) {
        "marked, range anchor"
    } else if marked(s, track.id()) {
        "marked"
    } else {
        "unmarked"
    };
    format!(
        "Select {}, {status} for group mix. X toggles mark, Shift+X adds the range from the last mark",
        track.name()
    )
}

fn close(s: &mut Studio, tx: &mut Tx, clear: bool) {
    let state = &mut s.mix.group;
    if clear {
        state.selection = None;
    }
    state.generation = state.generation.wrapping_add(1);
    state.editing = false;
    if state.error.take().as_deref() == Some(s.notice.as_str()) {
        s.notice.clear();
    }
    tx.focus("mix-bank", false);
    tx.instant();
}

pub(super) fn discard_stale(s: &mut Studio, tx: &mut Tx) -> bool {
    if s.mix.group.selection.is_none() || selection(s).is_some() {
        return false;
    }
    if s.mix.group.editing {
        close(s, tx, true);
        s.notice = "Mixer changed · mark the strips again".into();
    } else {
        s.mix.group.selection = None;
        tx.instant();
    }
    true
}

pub(super) fn busy(s: &Studio) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if s.mix.navigator.is_open() {
        return true;
    }
    s.automation.active()
        || s.mix.entry.is_some()
        || s.mix.routing_entry.is_some()
        || s.mix.popup.is_some()
        || !s.mix.sends.gestures.is_empty()
        || s.mix.controls.borrow().values().any(Control::active)
        || s.mix
            .routing_controls
            .borrow()
            .values()
            .any(Control::active)
}

fn toggle(s: &mut Studio, id: TrackId, extend: bool, tx: &mut Tx) {
    if s.mix.group.editing || busy(s) || (extend && discard_stale(s, tx)) {
        return;
    }
    let bank = bank::Projection::for_view(s);
    let position = |id| {
        bank.order
            .iter()
            .position(|strip| *strip == MixerStrip::Track(id))
    };
    let Some(end) = position(id) else { return };
    if selection(s).is_none() {
        s.mix.group.selection = Some(Selection {
            session: s.session_id,
            snapshot: s.song.doc().clone(),
            revision: s.song.ctl.document_revision(),
            folded: s.mix.folded_groups.clone(),
            tracks: HashSet::new(),
            anchor: None,
        });
    }
    let state = &mut s.mix.group;
    let group = state.selection.as_mut().unwrap();
    if extend && let Some(start) = group.anchor.and_then(position) {
        // Bank order already excludes folded children. Add to the existing
        // marks without moving the anchor or erasing noncontiguous members.
        for strip in &bank.order[start.min(end)..=start.max(end)] {
            if let MixerStrip::Track(track) = strip {
                group.tracks.insert(*track);
            }
        }
    } else if group.tracks.insert(id) || extend {
        group.anchor = Some(id);
    } else {
        group.tracks.remove(&id);
        if group.anchor == Some(id) {
            group.anchor = None;
        }
        if group.tracks.is_empty() {
            state.selection = None;
        }
    }
    state.generation = state.generation.wrapping_add(1);
    tx.focus("mix-bank", false);
    tx.instant();
}

pub(super) fn mark(s: &Studio, track: &Track, index: usize, t: Tokens) -> El {
    let id = track.id();
    let checked = marked(s, id);
    let generation = s.mix.group.generation;
    let revision = s.song.ctl.document_revision();
    let session = s.session_id;
    // A held pointer press must not follow a new document or changed marks.
    el().key(format!(
        "mix-mark-owner-{session}-{revision}-{generation}-{id}"
    ))
    .size(32., 20.)
    .child(
        route_text_button(
            format!("mix-mark-{id}"),
            format!("Mark {} for group mix (X)", track.name()),
            format!("{}{:02}", if checked { "✓" } else { "+" }, index + 1),
            checked,
            [32., 20.],
            "X toggles · Shift+X adds the range from the last mark · G edits · Esc clears".into(),
            t,
        )
        .focusable(false)
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if s.session_id == session
                && s.song.ctl.document_revision() == revision
                && s.mix.group.generation == generation
                && !s.mix.group.editing
                && !busy(s)
            {
                s.mix.control_row = MixerControlRow::Select;
                s.mix.control_column = 0;
                move_mixer_cursor(s, MixerStrip::Track(id), tx);
                toggle(s, id, tx.mods().shift, tx);
            }
        }),
    )
}

fn open(s: &mut Studio, tx: &mut Tx) {
    if s.mix.group.editing || busy(s) || discard_stale(s, tx) {
        return;
    }
    let Some(group) = selection(s) else {
        s.notice = "Mark strips with X or their numbered buttons first".into();
        return;
    };
    let stats = Stats::read(group);
    // Keep and Master are distinct. Capture only real group buses by ID;
    // numbering also distinguishes two groups with the same display name.
    let mut outputs = vec![
        OutputChoice {
            target: None,
            label: "Keep".into(),
            reason: None,
        },
        OutputChoice {
            target: Some(MixerStrip::Master),
            label: "Master".into(),
            reason: None,
        },
    ];
    for (i, track) in group.snapshot.tracks().iter().enumerate() {
        let Ok(patch) = v2::Patch::read(track) else {
            continue;
        };
        if group.tracks.contains(&track.id()) {
            if patch
                .output
                .is_some_and(|id| group.snapshot.track(id).is_none())
            {
                outputs[0].reason = Some(format!(
                    "Strip {:02} bus missing · choose Master or a group",
                    i + 1
                ));
            }
        } else if patch.role == v2::Role::Group {
            outputs.push(OutputChoice {
                target: Some(MixerStrip::Track(track.id())),
                label: format!("{:02} {}", i + 1, track.name()),
                reason: None,
            });
        }
    }
    let state = &mut s.mix.group;
    state.generation = state.generation.wrapping_add(1);
    state.editing = true;
    state.drafts = Default::default();
    state.absolute = [false; 2];
    state.switches = [None; 2];
    state.outputs = outputs;
    state.output = 0;
    state.stats = stats;
    tx.focus(GAIN, false);
    tx.instant();
}

// Check only the newly highlighted bus, never on meter refresh. The engine's
// graph validator includes device keys and duck dependencies. The controller
// still validates the complete submitted edit before publication.
fn check_bus(s: &Studio, group: &Selection, bus: TrackId) -> Result<(), String> {
    if s.song.ctl.track_locked(bus).map_err(|e| e.to_string())? {
        return Err("Unlock this bus or choose another output".into());
    }
    let mut tracks = group.snapshot.tracks().to_vec();
    for (i, track) in tracks.iter_mut().enumerate() {
        if !group.tracks.contains(&track.id()) {
            continue;
        }
        let mut patch = v2::Patch::read(track)?;
        if let Some(send) = patch.sends.iter().position(|send| send.target == bus) {
            return Err(format!(
                "Remove send {} on strip {:02} or change output",
                send + 1,
                i + 1
            ));
        }
        if patch.output != Some(bus) {
            patch.output = Some(bus);
            *track = Arc::new(patch.apply(track)?);
        }
    }
    rizz_engine::mix::validate_graph(&group.snapshot.as_ref().clone().with_tracks(tracks))
}

fn cycle_output(s: &mut Studio, backwards: bool) {
    let state = &s.mix.group;
    let len = state.outputs.len();
    let next = (state.output + if backwards { len - 1 } else { 1 }) % len;
    let blocked = match (selection(s), state.outputs[next].target) {
        (Some(group), Some(MixerStrip::Track(bus))) => check_bus(s, group, bus).err(),
        _ => None,
    };
    let state = &mut s.mix.group;
    state.output = next;
    if state.outputs[next].target.is_some() {
        state.outputs[next].reason = blocked;
    }
    if state.error.take().as_deref() == Some(s.notice.as_str()) {
        s.notice.clear();
    }
}

pub(super) fn shortcut(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    match &event.key {
        Key::Text(k) if k.eq_ignore_ascii_case("x") => {
            if let Some(MixerStrip::Track(id)) =
                resolve_mixer_cursor(s, &bank::Projection::for_view(s).order)
            {
                toggle(s, id, event.mods.shift, tx);
            }
        }
        Key::Text(k) if k.eq_ignore_ascii_case("g") => open(s, tx),
        Key::Escape if count(s) > 0 => close(s, tx, true),
        _ => return false,
    }
    true
}

pub(super) fn trigger(s: &Studio, count: usize, t: Tokens) -> El {
    let generation = s.mix.group.generation;
    let session = s.session_id;
    el().key(format!("mix-marked-{session}-{generation}"))
        .size(82., 24.)
        .child(
            route_text_button(
                "mix-group-edit".into(),
                format!("Edit gain, pan, mute, solo and output for {count} marked strips (G)"),
                format!("Group {count} · G"),
                true,
                [82., 24.],
                "X marks · Shift+X adds a range · G edits mix and output · Escape clears".into(),
                t,
            )
            .focusable(false)
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if s.session_id == session && s.mix.group.generation == generation {
                    open(s, tx);
                }
            }),
        )
}

// A 120-point pan move or +10 dB can be valid in relative mode.
fn signed(edit: &TextEdit, unit: &str) -> Option<f32> {
    let value = edit.text.trim().to_ascii_lowercase().replace('−', "-");
    value
        .strip_suffix(unit)
        .unwrap_or(&value)
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
}

struct Request {
    db: f32,
    pan: f32,
    set: Vec<TrackMix>,
}

fn request(state: &State) -> Result<Request, (&'static str, &'static str)> {
    let [db, pan] = &state.drafts;
    let mut edit = Request {
        db: 0.,
        pan: 0.,
        set: Vec::new(),
    };
    if !db.text.trim().is_empty() {
        if state.absolute[0] {
            let value = Parameter::Volume
                .parse(&db.text)
                .ok()
                .and_then(Db::new)
                .ok_or(("Set gain to −∞ or −150…+6 dB", GAIN))?;
            edit.set.push(TrackMix::Volume(value));
        } else {
            edit.db = signed(db, "db").ok_or(("Enter a finite gain offset in dB", GAIN))?;
        }
    }
    if !pan.text.trim().is_empty() {
        let value = signed(pan, "%").ok_or(("Enter signed pan in %", PAN))? / 100.;
        if state.absolute[1] {
            if !(-1.0..=1.0).contains(&value) {
                return Err(("Set pan to −100…+100%", PAN));
            }
            edit.set.push(TrackMix::Pan(value));
        } else {
            edit.pan = value;
        }
    }
    if let Some(on) = state.switches[0] {
        edit.set.push(TrackMix::Mute(on));
    }
    if let Some(on) = state.switches[1] {
        edit.set.push(TrackMix::Solo(on));
    }
    Ok(edit)
}

fn submit(s: &mut Studio, generation: u64, tx: &mut Tx) {
    if !s.mix.group.editing || generation != s.mix.group.generation || discard_stale(s, tx) {
        return;
    }
    let Some(group) = selection(s) else {
        return;
    };
    let (message, focus) = match request(&s.mix.group) {
        Err((message, focus)) => (message.to_owned(), focus),
        _ if busy(s) => ("Finish the active edit first".to_owned(), GAIN),
        Ok(edit) => {
            let snapshot = group.snapshot.clone();
            let revision = group.revision;
            let ids: Vec<_> = group.tracks.iter().copied().collect();
            let state = &s.mix.group;
            let choice = &state.outputs[state.output];
            let output = choice.target;
            if output.is_some()
                && let Some(reason) = routing_block(s)
            {
                s.mix.group.error = Some(reason.into());
                tx.focus("mix-group-output", false);
                tx.instant();
                return;
            }
            if output.is_some()
                && let Some(reason) = &choice.reason
            {
                s.mix.group.error = Some(reason.clone());
                tx.focus("mix-group-output", false);
                tx.instant();
                return;
            }
            s.run(|ctl| match output {
                None => ctl.edit_group_mix(&snapshot, revision, &ids, edit.db, edit.pan, &edit.set),
                Some(strip) => {
                    let target = match strip {
                        MixerStrip::Master => None,
                        MixerStrip::Track(id) => Some(id),
                    };
                    ctl.route_group_mix(
                        &snapshot,
                        revision,
                        &ids,
                        target,
                        [edit.db, edit.pan],
                        &edit.set,
                    )
                }
            });
            if s.notice.is_empty() {
                close(s, tx, true);
                return;
            }
            let (min, max) = s.mix.group.stats.pan;
            let focus = if min + edit.pan < -1. || max + edit.pan > 1. {
                PAN
            } else if output.is_some() {
                "mix-group-output"
            } else {
                GAIN
            };
            (s.notice.clone(), focus)
        }
    };
    s.mix.group.error = Some(message);
    tx.focus(focus, false);
    tx.instant();
}

#[cfg(feature = "workspace-experimental")]
fn summary(s: &Studio, t: Tokens, width: f32) -> El {
    use crate::workspace_ui::strip_meter::{GroupValue, NarrowGroupModel, group_view};
    fn spread(min: f32, max: f32) -> GroupValue {
        if min == max {
            GroupValue::Uniform(min)
        } else {
            GroupValue::Mixed { min, max }
        }
    }
    s.mix
        .group
        .summary
        .view("mix-group-summary", move |s: &Studio, cx| {
            let Some(group) = selection(s) else {
                return el();
            };
            let state = &s.mix.group;
            let stats = &state.stats;
            let Some((min_db, max_db)) = stats.gain_limits(state.absolute[0]) else {
                return text("All selected faders are silent · use Absolute to set gain")
                    .font(CAPTION)
                    .color(t.text);
            };
            let (quiet, loud) = stats
                .finite_db
                .unwrap_or((f32::NEG_INFINITY, f32::NEG_INFINITY));
            let model = NarrowGroupModel {
                key: "mix".into(),
                count: group.tracks.len(),
                gain: spread(
                    if stats.silent > 0 {
                        f32::NEG_INFINITY
                    } else {
                        quiet
                    },
                    loud,
                ),
                pan: spread(stats.pan.0 * 100., stats.pan.1 * 100.),
                min_db,
                max_db,
                revision: group.revision,
            };
            group_view(s, cx, t, &model, width)
        })
        .size(width, 36.)
}

// Passive projection: group edits have no automation region to acknowledge.
#[cfg(feature = "workspace-experimental")]
impl crate::workspace_ui::matrix_ext::MatrixExtHost for Studio {}

#[cfg(feature = "workspace-experimental")]
fn matrix(s: &Studio, t: Tokens, width: f32) -> El {
    use crate::workspace_ui::matrix_ext::{
        self, AdjustmentTarget, GroupOutput, MatrixExtModel, ProcessState,
    };
    s.mix
        .group
        .matrix
        .view("mix-group-matrix", move |s: &Studio, cx| {
            let Some(group) = selection(s) else {
                return el();
            };
            let state = &s.mix.group;
            let target = if group.tracks.len() == 1 {
                let Some(track) = group
                    .tracks
                    .iter()
                    .next()
                    .and_then(|id| group.snapshot.track(*id))
                else {
                    return el();
                };
                AdjustmentTarget::SingleChannel {
                    label: track.name().into(),
                }
            } else {
                AdjustmentTarget::SelectedMembers {
                    group: "mixer bank".into(),
                    count: group.tracks.len() as u32,
                }
            };
            let choice = &state.outputs[state.output];
            let output = match (choice.target, &choice.reason) {
                (None, Some(reason)) => GroupOutput::Missing {
                    reason: reason.clone(),
                },
                (None, None) => GroupOutput::Keep,
                (Some(MixerStrip::Master), _) => GroupOutput::Master,
                (Some(MixerStrip::Track(_)), Some(reason)) => GroupOutput::Incompatible {
                    reason: reason.clone(),
                },
                (Some(MixerStrip::Track(_)), None) => GroupOutput::NamedBus(choice.label.clone()),
            };
            let process = if s.lost || s.frame.as_ref().is_some_and(|f| f.device_lost) {
                ProcessState::Offline {
                    reason: "Reconnect audio in Settings to monitor".into(),
                }
            } else if s.null {
                ProcessState::Offline {
                    reason: "Choose an output device in Settings to monitor".into(),
                }
            } else {
                ProcessState::Active
            };
            let model = MatrixExtModel {
                key: "mix-group".into(),
                target,
                output,
                feedback: None,
                process,
                session: state.generation,
                revision: group.revision,
            };
            matrix_ext::view(s, cx, t, &model, width).focusable(false)
        })
        .size(width, 60.)
}

pub(super) fn editor(s: &Studio, w: f32, h: f32, t: Tokens) -> Option<El> {
    let state = &s.mix.group;
    if !state.editing {
        return None;
    }
    let generation = state.generation;
    let session = s.session_id;
    let n = state.selection.as_ref()?.tracks.len();
    let width = (w - 8.).clamp(1., 552.);
    let inner = (width - 20.).max(1.);
    let header = if h >= 160. { 22. } else { 0. };
    let extra = if WORKSPACE && width >= 520. && h >= 206. {
        40.
    } else {
        0.
    };
    let matrix_h = if extra > 0. && h >= 270. { 64. } else { 0. };
    let height = 136. + header + extra + matrix_h;
    let top = 4. + header + extra + matrix_h;
    let title = if state.outputs.len() == 2 {
        format!("{n} marked · No other group bus · Add one with + Return")
    } else {
        format!("{n} marked · Base mix · Blank keeps · Automation unchanged")
    };
    let mut dialog = el()
        .key(format!("mix-group-dialog-{session}-{generation}"))
        .role("dialog")
        .label(title.clone())
        .modal_tx(true, move |s: &mut Studio, tx| {
            if s.session_id == session && s.mix.group.generation == generation {
                close(s, tx, false);
            }
        })
        .focus_return("mix-bank")
        .size(width, height)
        .fill(t.raised)
        .border(1., t.stroke)
        .radius(6.);
    if header > 0. {
        dialog = dialog.child(
            text(title)
                .font(CAPTION)
                .color(t.text)
                .w(inner)
                .truncate_fade()
                .absolute(10., 5.),
        );
    }
    #[cfg(feature = "workspace-experimental")]
    if extra > 0. {
        dialog = dialog.child(summary(s, t, inner).absolute(10., 26.));
        if matrix_h > 0. {
            dialog = dialog.child(matrix(s, t, inner).absolute(10., 26. + extra));
        }
    }
    let field_w = (inner - 10.).max(2.) / 2.;
    let ranges = state.stats.ranges(state.absolute);
    let axes = ["Gain dB", "Pan %"];
    let labels = [0, 1].map(|i| {
        format!(
            "{} · {}",
            axes[i],
            if state.absolute[i] {
                "Absolute"
            } else {
                "Relative"
            }
        )
    });
    // Keep the two fields adjacent in the tab order for quick offset edits.
    for (i, key) in [GAIN, PAN].into_iter().enumerate() {
        let x = 10. + i as f32 * (field_w + 10.);
        let field = rune::text_input(&state.drafts[i], NUMBER)
            .key(key)
            .label(format!("{} · {ranges}", labels[i]))
            .single_line()
            .size(field_w, 26.)
            .padding(3.)
            .color(t.text)
            .fill(t.background)
            .radius(3.)
            .border(1., t.stroke)
            .focus_ring(2., 1., t.accent)
            .help("Blank keeps this control · − left / + right · Enter applies all changes")
            .on_edit(move |s: &mut Studio| {
                let state = &mut s.mix.group;
                if s.session_id == session && state.editing && generation == state.generation {
                    &mut state.drafts[i]
                } else {
                    &mut state.retired
                }
            })
            .on_input_change(move |s: &mut Studio, _| {
                if s.session_id == session
                    && s.mix.group.generation == generation
                    && s.mix.group.error.take().as_deref() == Some(s.notice.as_str())
                {
                    s.notice.clear();
                }
            })
            .on_submit(move |s: &mut Studio, tx| {
                if s.session_id == session {
                    submit(s, generation, tx);
                }
            });
        let field = if i == 0 { field.autofocus() } else { field };
        dialog = dialog.child(field.absolute(x, top + 28.));
    }
    let choice = &state.outputs[state.output];
    let switch_w = ((inner - 12.) / 3.).max(1.);
    for (index, key) in ["gain-mode", "pan-mode", "mute", "solo", "output"]
        .into_iter()
        .enumerate()
    {
        let mode = index < 2;
        let i = if mode { index } else { index - 2 };
        let output = key == "output";
        let (label, checked, help) = if mode {
            (
                labels[i].clone(),
                state.absolute[i],
                "Switch Relative (add to each) / Absolute (set all). Relative gain keeps −∞ silent.",
            )
        } else if output {
            (
                format!("Out · {}", choice.label),
                state.output != 0,
                if state.outputs.len() == 2 {
                    "Keep or Master only · add a Group via + Return or unmark a group bus"
                } else {
                    "Left/Right cycles Keep, Master and group buses. Apply changes all marked strips together."
                },
            )
        } else {
            let name = ["Mute", "Solo"][i];
            let choice = match state.switches[i] {
                None => "Keep",
                Some(true) => "Set on",
                Some(false) => "Set off",
            };
            (
                format!("{name} {}/{n} · {choice}", state.stats.enabled[i]),
                state.switches[i].is_some(),
                "Count currently on · cycle Keep / Set all on / Set all off",
            )
        };
        let (width, gap) = if mode { (field_w, 10.) } else { (switch_w, 6.) };
        let mut visible = label.clone();
        let limit = ((width - 6.) / 5.6).max(1.) as usize;
        if visible.chars().count() > limit {
            visible = visible.chars().take(limit - 1).chain(['…']).collect();
        }
        let accessible = if output {
            format!("{label} · {}", choice.reason.as_deref().unwrap_or(help))
        } else {
            label.clone()
        };
        let button = route_text_button(
            format!("mix-group-{key}"),
            accessible.clone(),
            visible,
            checked,
            [width, 24.],
            if output {
                accessible
            } else {
                format!("{label} · {help}")
            },
            t,
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if s.session_id != session
                || s.mix.group.generation != generation
                || discard_stale(s, tx)
            {
                return;
            }
            if output {
                cycle_output(s, tx.mods().shift);
                tx.instant();
                return;
            }
            let state = &mut s.mix.group;
            if mode {
                state.absolute[i] = !state.absolute[i];
            } else {
                state.switches[i] = match state.switches[i] {
                    None => Some(true),
                    Some(true) => Some(false),
                    Some(false) => None,
                };
            }
            if state.error.take().as_deref() == Some(s.notice.as_str()) {
                s.notice.clear();
            }
            tx.instant();
        });
        let button = if output {
            button.on_key_preview(move |s: &mut Studio, event, tx| {
                if !matches!(event.key, Key::Left | Key::Right)
                    || s.session_id != session
                    || s.mix.group.generation != generation
                    || discard_stale(s, tx)
                {
                    return false;
                }
                cycle_output(s, event.key == Key::Left);
                tx.instant();
                true
            })
        } else {
            button
        };
        let x = 10. + i as f32 * (width + gap);
        dialog = dialog.child(button.absolute(x, if mode { top } else { top + 58. }));
    }
    let hint = if let Some(error) = state.error.as_ref().or(choice.reason.as_ref()) {
        let advisory = state.error.is_none() && choice.target.is_none();
        text(error.clone())
            .key(if advisory {
                "mix-group-warning"
            } else {
                "mix-group-error"
            })
            .role(if advisory { "status" } else { "alert" })
            .color(if advisory { t.warning } else { t.danger })
            .help(error.clone())
    } else {
        text(ranges.clone())
            .key("mix-group-limits")
            .help(ranges)
            .color(t.secondary)
    };
    dialog = dialog.child(
        hint.font(CAPTION)
            .w(inner)
            .truncate_fade()
            .absolute(10., top + 84.),
    );
    let button_w = ((inner - 12.) / 3.).clamp(1., 84.);
    for (i, (key, label)) in [
        ("clear", "Clear marks"),
        ("cancel", "Cancel"),
        ("apply", "Apply"),
    ]
    .into_iter()
    .enumerate()
    {
        let button = route_text_button(
            format!("mix-group-{key}"),
            label.into(),
            label,
            false,
            [button_w, 26.],
            label.into(),
            t,
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if s.session_id != session || s.mix.group.generation != generation {
                return;
            }
            if key == "apply" {
                submit(s, generation, tx);
            } else {
                close(s, tx, key == "clear");
            }
        });
        let x = if i == 0 {
            10.
        } else {
            width - 10. - button_w - (2 - i) as f32 * (button_w + 6.)
        };
        dialog = dialog.child(button.absolute(x, top + 102.));
    }
    Some(dialog.absolute((w - width) / 2., ((h - height) / 2.).max(0.)))
}
