//! Private Notes-page composition. One off-thread dry print at a time; the
//! arrangement always plays the ordinary verified clip through the track mix.
use super::{Page, Palette, Studio, manifold as ui};
use rizz_core::{DeviceId, TrackId};
use rizz_engine::automation::{Point, Shape};
use rizzdaw_rune::controller::manifold::{
    Attack, Instrument, Source, Values, inspect, print::Prepared, score::Note,
};
use rune::{Cx, El, ScrollSpec, Tx, col, row};
use std::{sync::mpsc, time::Duration};
use ui::state::PrintAvailability;

const BAR: i64 = 3840;
const STEP: i64 = 240;

#[cfg(test)]
#[path = "native_part/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "manifold/studio_print_tests.rs"]
mod studio_print_tests;

#[cfg(feature = "workspace-experimental")]
#[path = "discovery/native.rs"]
pub(crate) mod discovery;
#[cfg(feature = "workspace-experimental")]
#[path = "native_part/strings.rs"]
mod strings;
#[cfg(feature = "workspace-experimental")]
pub(crate) use strings::{capture_strings, workspace_minimum, workspace_sync, workspace_view};

#[derive(Default)]
pub struct State {
    #[cfg(feature = "workspace-experimental")]
    strings: strings::State,
    panel: Option<ui::State>,
    audition: Option<([f32; 7], bool)>,
    bound: Option<(TrackId, DeviceId, u64)>,
    generation: u64,
    tone: bool,
    bar: i64,
    octave: i32,
    cursor: (usize, usize),
    lane_tick: Option<i64>,
    last_release: Option<i64>,
    printed: bool,
    job: Option<PrintJob>,
}

struct PrintJob {
    #[cfg(feature = "workspace-experimental")]
    target: PrintTarget,
    result: mpsc::Receiver<anyhow::Result<Prepared>>,
}

fn selected(s: &Studio) -> Option<(TrackId, Instrument)> {
    let t = s.song.doc().tracks().get(s.track)?;
    if !crate::typing::native_candidate(t) {
        return None;
    }
    let Source::Native(part) = inspect(s.song.doc(), t.id(), true).ok()? else {
        return None;
    };
    Some((t.id(), part))
}

pub fn add(s: &mut Studio) {
    if !crate::tracks::can_create(s) {
        return;
    }
    let snapshot = s.song.doc().clone();
    let mut added = None;
    s.run(|ctl| {
        added = Some(ctl.add_manifold_track(&snapshot)?);
        Ok(())
    });
    if let Some(i) = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| Some(t.id()) == added)
    {
        crate::forge::track_added(s);
        s.select_track(i);
        s.reveal_track();
        s.native.tone = false;
        s.native.bar = 0;
        s.native.octave = 0;
        s.native.cursor = (0, 0);
        open_editor(s);
    }
}

pub(super) fn open_editor(s: &mut Studio) {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::active(s) {
        crate::workspace::activate_editor(s, crate::workspace::Panel::Strings);
        let track = s.song.doc().tracks().get(s.track);
        if !discovery::busy(s) && !track.is_some_and(|t| crate::typing::native_candidate(t)) {
            s.notice = "Select a Strings track or use Edit → Add Strings for a new part".into();
        }
        return;
    }
    s.switch(Page::Notes);
    sync(s);
}

fn array(v: Values) -> [f32; 7] {
    [
        v.decay,
        v.brightness,
        v.pick_position,
        v.stiffness,
        v.bow_pressure,
        v.stereo_width,
        v.level,
    ]
}

fn supply_lanes(panel: &mut ui::State, instance: ui::InstanceId, part: &Instrument, tick: i64) {
    let values = part.at_tick(tick);
    for (key, points, value) in [
        ("decay", &part.lanes().decay, values.decay),
        ("brightness", &part.lanes().brightness, values.brightness),
    ] {
        let active = !points.is_empty();
        let _ = ui::reduce(
            panel,
            ui::Action::SupplyLane {
                instance,
                key,
                lane: ui::state::Lane {
                    exists: active,
                    active,
                    supplied_value: active.then_some(value),
                    stamp: tick.max(0) as u64,
                },
            },
        );
    }
}

fn sync(s: &mut Studio) -> bool {
    if s.page != Page::Notes {
        #[cfg(feature = "workspace-experimental")]
        if crate::workspace::mounted(s, crate::workspace::Panel::Notes)
            && s.song.doc().tracks().get(s.track).is_some_and(|track| {
                crate::typing::native_candidate(track)
                    && (!draft_pending(s)
                        || s.native.bound.is_some_and(|(id, _, _)| id == track.id()))
            })
        {
            return sync_panel(s, false);
        }
        return false;
    }
    let show_lanes = s.native.tone;
    sync_panel(s, show_lanes)
}

// Compose and Notes use one guarded editor. Only the native poll owns the
// print receiver; refreshing a second presentation never polls that job.
fn sync_panel(s: &mut Studio, show_lanes: bool) -> bool {
    let rev = s.song.ctl.document_revision();
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return false;
    };
    if s.native
        .bound
        .is_some_and(|(id, _, r)| id == track.id() && r == rev)
    {
        if show_lanes
            && s.native.lane_tick != Some(s.anchor)
            && let Some((_, part)) = selected(s)
            && let Some(panel) = &mut s.native.panel
            && let Some(handle) = panel.editor.as_ref().map(|editor| editor.instance)
        {
            supply_lanes(panel, handle, &part, s.anchor);
            s.native.lane_tick = Some(s.anchor);
            return true;
        }
        return false;
    }
    let Some((id, part)) = selected(s) else {
        return false;
    };
    let owner = part.instance();
    // Tracks → Edit part can bypass Compose's selection guard. The single
    // editor must not be rebound while its previous draft needs a decision.
    let pending = draft_pending(s);
    if pending
        && !s
            .native
            .bound
            .is_some_and(|(track, device, _)| (track, device) == (id, owner))
    {
        return false;
    }
    s.native.printed = part.has_backing();
    s.native.last_release = part.notes().iter().map(|n| n.start + n.duration).max();
    s.native.lane_tick = Some(s.anchor);
    let applied = array(part.base());
    if pending
        && let Some(panel) = s.native.panel.as_mut()
        && let Some((tid, device, _)) = s.native.bound
        && (tid, device) == (id, owner)
        && let Some(editor) = &panel.editor
    {
        let instance = editor.instance;
        supply_lanes(panel, instance, &part, s.anchor);
        let _ = ui::reduce(
            panel,
            ui::Action::HostReplaced {
                instance,
                revision: rev,
                applied,
            },
        );
        s.native.bound = Some((id, owner, rev));
        return true;
    }
    // The UI's u64 is an ephemeral handle. Never truncate a persisted UUID.
    s.native.generation = s.native.generation.wrapping_add(1);
    let handle = ui::InstanceId(s.native.generation);
    let mut panel = ui::State {
        instances: vec![ui::Instance {
            id: handle,
            name: track.name().to_owned(),
            health: ui::Health::Ready,
            applied,
            revision: rev,
            original_bytes: None,
        }],
        editor: None,
        add_flow: Default::default(),
        presets: Vec::new(),
        preset_search: Default::default(),
        favorites_only: false,
        favorite_keys: s
            .native
            .panel
            .as_ref()
            .map(|x| x.favorite_keys.clone())
            .unwrap_or_default(),
        replacement: None,
        parked: Default::default(),
        pending_instance_switch: None,
        list_cursor: 0,
        notice: None,
    };
    for preset in rizz_manifold_instrument::FACTORY_PRESETS {
        if let Ok(values) = ui::descriptor::parse_core_state(preset.state_json) {
            let key = format!(
                "strings/{}",
                preset.name.to_ascii_lowercase().replace(' ', "-")
            );
            panel.presets.push(ui::Preset {
                favorite: panel.favorite_keys.contains(&key),
                key,
                name: preset.name.into(),
                values,
            });
        }
    }
    let _ = ui::reduce(&mut panel, ui::Action::OpenEditor(handle));
    supply_lanes(&mut panel, handle, &part, s.anchor);
    s.native.panel = Some(panel);
    s.native.bound = Some((id, owner, rev));
    certify_print(s);
    true
}

fn patch_attack(panel: &ui::State, values: [f32; 7], fallback: Attack) -> Attack {
    match panel.presets.iter().find(|p| p.values == values) {
        Some(p) if matches!(p.key.as_str(), "strings/glass-bow" | "strings/velvet-bow") => {
            Attack::Bow
        }
        Some(_) => Attack::Pluck,
        None => fallback,
    }
}

impl ui::Host for Studio {
    fn manifold(&self) -> &ui::State {
        self.native.panel.as_ref().expect("mounted native panel")
    }
    fn manifold_mut(&mut self) -> &mut ui::State {
        self.native.panel.as_mut().expect("mounted native panel")
    }
    fn development_fixture(&self) -> bool {
        false
    }
    fn has_print_control(&self) -> bool {
        true
    }
    fn commit_revision(&self) -> Option<u64> {
        Some(self.song.ctl.document_revision())
    }
    fn emit_batch(&mut self, intents: Vec<ui::Intent>) {
        if let [ui::Intent::PrintRequested { instance, revision }] = intents.as_slice() {
            print(self, *instance, *revision);
            return;
        }
        let Some(ui::Intent::SetParam { instance, .. }) = intents.first() else {
            return;
        };
        let instance = *instance;
        let Some((track, owner, rev)) = self.native.bound else {
            return;
        };
        let Some((id, state)) = selected(self) else {
            return;
        };
        if (track, owner, rev) != (id, state.instance(), self.song.ctl.document_revision()) {
            self.notice = "Selection changed · reopen the instrument".into();
            return;
        }
        if self.manifold().instance(instance).is_none() {
            return;
        }
        let mut base = state.base();
        for intent in intents {
            let ui::Intent::SetParam {
                instance: handle,
                key,
                value,
            } = intent
            else {
                return;
            };
            if handle != instance {
                return;
            }
            match key {
                "decay" => base.decay = value,
                "brightness" => base.brightness = value,
                "pickPosition" => base.pick_position = value,
                "stiffness" => base.stiffness = value,
                "bowPressure" => base.bow_pressure = value,
                "stereoWidth" => base.stereo_width = value,
                "level" => base.level = value,
                _ => return,
            }
        }
        if base == state.base() {
            return;
        }
        let snapshot = self.song.doc().clone();
        let attack = patch_attack(self.manifold(), array(base), state.attack());
        self.run(|c| c.apply_string_patch(&snapshot, id, owner, base, attack));
        let committed = self.song.ctl.document_revision();
        if committed != rev {
            self.native.bound = Some((id, owner, committed));
            certify_print(self);
        }
    }
}

// A cell is a toggle, so replaying an add on a different score can delete
// a note. Bind the displayed score even when the full editor isn't mounted.
#[derive(Clone, Copy)]
struct PartTarget {
    session: rizz_core::ProjectId,
    revision: u64,
    track: TrackId,
    instance: DeviceId,
}

impl PartTarget {
    fn capture(s: &Studio, track: TrackId, instance: DeviceId) -> Self {
        Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            track,
            instance,
        }
    }

    fn resolve(self, s: &Studio) -> Option<(TrackId, Instrument)> {
        // Undo can restore the exact Arc; selection alone doesn't bump revision.
        if self.session != s.session_id || self.revision != s.song.ctl.document_revision() {
            return None;
        }
        selected(s).filter(|(id, part)| *id == self.track && part.instance() == self.instance)
    }

    fn restore(self, s: &mut Studio, snapshot: &std::sync::Arc<rizz_core::Document>) {
        if self.resolve(s).is_none() {
            return;
        }
        s.run(|c| c.restore_manifold_part(snapshot, self.track, self.instance));
        sync(s);
    }
}

fn toggle(s: &mut Studio, target: PartTarget, start: i64, key: u8) {
    let Some((id, state)) = target.resolve(s) else {
        return;
    };
    let snapshot = s.song.doc().clone();
    let mut notes = state.notes().to_vec();
    if let Some(i) = notes
        .iter()
        .position(|n| n.start == start && n.key == key && n.channel == 0)
    {
        notes.remove(i);
    } else {
        let Some(occurrence) = (1..=4097).find(|n| notes.iter().all(|note| note.occurrence != *n))
        else {
            return;
        };
        notes.push(Note {
            occurrence,
            channel: 0,
            key,
            velocity: 96,
            start,
            duration: STEP,
        });
        notes.sort_by_key(|n| n.start);
    }
    s.run(|ctl| ctl.replace_manifold_notes(&snapshot, id, state.instance(), notes));
    sync(s);
}

fn lane(s: &mut Studio, target: PartTarget, decay: bool, tick: i64) {
    let Some((id, state)) = target.resolve(s) else {
        return;
    };
    let snapshot = s.song.doc().clone();
    let mut lanes = state.lanes().clone();
    let points = if decay {
        &mut lanes.decay
    } else {
        &mut lanes.brightness
    };
    let levels = if decay {
        [0.25, 1., 3., 8.]
    } else {
        [0.12, 0.38, 0.65, 1.]
    };
    match points.binary_search_by_key(&tick, |p| p.tick) {
        Ok(i) => {
            if let Some(value) = levels.into_iter().find(|v| *v > points[i].value) {
                points[i].value = value;
            } else {
                points.remove(i);
            }
        }
        Err(i) => points.insert(
            i,
            Point {
                tick,
                value: levels[0],
                shape: Shape::Linear,
            },
        ),
    }
    s.run(|ctl| ctl.apply_manifold_edit(&snapshot, id, state.instance(), state.base(), lanes));
    sync(s);
}

pub(crate) fn print_pending(s: &Studio) -> bool {
    s.native.job.is_some()
}

pub(crate) fn draft_pending(s: &Studio) -> bool {
    s.native.panel.as_ref().is_some_and(|p| {
        p.editor.as_ref().is_some_and(|e| {
            e.entry.is_some() || p.instance(e.instance).is_some_and(|i| e.dirty(i))
        })
    })
}

fn draft_owner(s: &Studio) -> Option<usize> {
    let (id, owner, _) = s.native.bound?;
    let index = s.song.doc().tracks().iter().position(|t| t.id() == id)?;
    let track = &s.song.doc().tracks()[index];
    if !track.clips().is_empty() || !crate::typing::native_candidate(track) {
        return None;
    }
    let Source::Native(part) = inspect(s.song.doc(), id, true).ok()? else {
        return None;
    };
    (part.instance() == owner && !part.has_backing()).then_some(index)
}

/// Permit independent history steps only when the same immutable track
/// survives. A pending plugin checkpoint can change which step is next.
pub(super) fn history_keeps_owner(s: &Studio, undo: bool) -> bool {
    let Some(index) = draft_owner(s) else {
        return false;
    };
    if s.song.ctl.plugin_changes_pending() || s.song.ctl.undo_stack().in_gesture() {
        return false;
    }
    let owner = &s.song.doc().tracks()[index];
    let mut history = s.song.ctl.undo_stack().clone();
    let next = if undo { history.undo() } else { history.redo() };
    next.is_none_or(|doc| {
        doc.track(owner.id())
            .is_some_and(|t| std::sync::Arc::ptr_eq(t, owner))
    })
}

/// A tempo or other-track edit did not replace this patch. Keep its draft
/// usable, without blessing a stale editor or a restored owner after ABA.
pub(super) fn retain_unmodified_owner(s: &mut Studio, before: &rizz_core::Document, revision: u64) {
    let Some((id, device, rev)) = s.native.bound else {
        return;
    };
    if rev != revision || !draft_pending(s) {
        return;
    }
    let Some((was, now)) = before.track(id).zip(s.song.doc().track(id)) else {
        return;
    };
    if !std::sync::Arc::ptr_eq(was, now) {
        return;
    }
    let Some(panel) = &mut s.native.panel else {
        return;
    };
    let Some(editor) = panel.editor.as_mut().filter(|e| !e.stale) else {
        return;
    };
    let Some(record) = panel.instances.iter_mut().find(|i| i.id == editor.instance) else {
        return;
    };
    if record.revision != editor.baseline_revision {
        return;
    }
    let current = s.song.ctl.document_revision();
    editor.baseline_revision = current;
    record.revision = current;
    s.native.bound = Some((id, device, current));
    s.native.lane_tick = None;
}

/// Return to the actual editor, never an unrelated track at the old index.
pub(super) fn reveal_draft(s: &mut Studio) {
    if !draft_pending(s) || s.prompt.is_some() || s.automation.active() {
        return;
    }
    if let Some(index) = draft_owner(s) {
        s.select_track(index);
        #[cfg(feature = "workspace-experimental")]
        if crate::workspace::active(s) {
            crate::workspace::activate_editor(s, crate::workspace::Panel::Strings);
            return;
        }
    } else if s.page == Page::Arrange {
        // Bypass the docked piano roll: a missing owner has no instrument
        // panel there. Standalone Notes provides the explicit discard action.
        s.switch(Page::Tracks);
    }
    s.switch(Page::Notes);
    s.native.tone = true;
    sync(s);
}

/// Only replace Forge's empty state. An opaque or unsupported Forge slot
/// still belongs to Forge even if the track also carries native metadata.
#[cfg(feature = "workspace-experimental")]
pub(crate) fn score_companion(s: &Studio) -> bool {
    s.song.doc().tracks().get(s.track).is_some_and(|track| {
        crate::typing::native_candidate(track)
            && matches!(
                rizzdaw_rune::controller::forge::read_forge_slot(track),
                Ok(None)
            )
    })
}

/// Don't expose duplicate controls, a second restore action, or a way to
/// advance the baseline of an unfinished draft via companion grid edits.
#[cfg(feature = "workspace-experimental")]
pub(crate) fn score_companion_hint(s: &Studio) -> Option<&'static str> {
    if crate::workspace::mounted(s, crate::workspace::Panel::Notes) {
        Some("Strings score is open in Piano Roll.")
    } else if s.native.job.is_some() {
        Some("Printing Strings…")
    } else if draft_pending(s) {
        Some("Apply or cancel the Strings draft to edit notes.")
    } else if !s.song.doc().tracks().get(s.track)?.clips().is_empty() {
        Some("Open Piano Roll to inspect the clips on this Strings track.")
    } else {
        None
    }
}

fn choose_attack(s: &mut Studio, target: PartTarget, attack: Attack) {
    let Some((id, part)) = target.resolve(s) else {
        return;
    };
    if draft_pending(s) {
        s.notice = "Apply or cancel the instrument draft first".into();
        return;
    }
    if part.attack() == attack {
        return;
    }
    let mut values = part.base();
    if attack == Attack::Bow && values.bow_pressure == 0. {
        values.bow_pressure = 0.52;
    }
    let snapshot = s.song.doc().clone();
    s.run(|ctl| ctl.apply_string_patch(&snapshot, id, part.instance(), values, attack));
    sync(s);
}

// Both presentations bind the gesture to this editor, not whichever track is
// selected when a retained callback eventually runs.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PrintTarget {
    track: TrackId,
    owner: DeviceId,
    instance: ui::InstanceId,
    revision: u64,
}

fn print_target(s: &Studio) -> Option<PrintTarget> {
    let (track, owner, revision) = s.native.bound?;
    let panel = s.native.panel.as_ref()?;
    let editor = panel.editor.as_ref()?;
    let record = panel.instance(editor.instance)?;
    (s.song.doc().tracks().get(s.track)?.id() == track
        && s.song.ctl.document_revision() == revision
        && editor.baseline_revision == revision
        && record.revision == revision)
        .then_some(PrintTarget {
            track,
            owner,
            instance: record.id,
            revision,
        })
}

fn print_end(s: &Studio) -> Result<i64, &'static str> {
    s.native
        .last_release
        .ok_or("Add notes before printing")?
        .checked_add(960)
        .ok_or("Print range exceeds the timeline")
}

// Read-only: never prepare a job in a view. The controller also checks
// transient restrictions (e.g. an open gesture) outside document revisions.
fn check_print(s: &Studio, target: PrintTarget) -> Result<(), String> {
    if s.native.job.is_some() {
        return Err("Printing Strings…".into());
    }
    s.song
        .ctl
        .check_manifold_print(target.track, target.owner, print_end(s)?)
        .map_err(|e| e.to_string())
}

fn print_offer(s: &Studio) -> Result<PrintTarget, String> {
    let target = print_target(s).ok_or("Selection changed · reopen the instrument")?;
    let (editor, record) = s
        .native
        .panel
        .as_ref()
        .ok_or("Select a Strings part")?
        .print_editor()?;
    editor.print_guard(record)?;
    check_print(s, target)?;
    Ok(target)
}

fn certify_print(s: &mut Studio) {
    let Some(target) = print_target(s) else {
        return;
    };
    let availability = match check_print(s, target) {
        Ok(()) => PrintAvailability::Available,
        Err(reason) => PrintAvailability::Unavailable { reason },
    };
    ui::dispatch(
        s,
        ui::Action::SupplyPrintAvailability {
            instance: target.instance,
            revision: target.revision,
            availability,
        },
    );
}

fn request_print(s: &mut Studio, target: PrintTarget) {
    if s.native.job.is_some() || print_target(s) != Some(target) {
        return;
    }
    certify_print(s);
    // A gesture, lock or draft may have changed since the button was drawn.
    if let Some(panel) = &s.native.panel
        && let Err(reason) = panel.print_status()
    {
        s.notice = reason.to_owned();
        return;
    }
    ui::dispatch(
        s,
        ui::Action::RequestPrint {
            instance: target.instance,
            revision: target.revision,
        },
    );
}

fn print(s: &mut Studio, instance: ui::InstanceId, revision: u64) {
    let Some(target) = print_target(s) else {
        return;
    };
    if (instance, revision) != (target.instance, target.revision)
        || s.native.job.is_some()
        || s.native
            .panel
            .as_ref()
            .is_none_or(|p| p.print_status().is_err())
    {
        return;
    }
    let Ok(end) = print_end(s) else { return };
    // Preparation rechecks the persisted device, part and audio readiness.
    let request = match s
        .song
        .ctl
        .prepare_manifold_print(target.track, target.owner, end)
    {
        Ok(v) => v,
        Err(e) => {
            s.notice = e.to_string();
            return;
        }
    };
    let (send, rx) = mpsc::sync_channel(1);
    match std::thread::Builder::new()
        .name("manifold-print".into())
        .spawn(move || {
            let _ = send.send(request.render_native());
        }) {
        Ok(_) => {
            s.native.job = Some(PrintJob {
                #[cfg(feature = "workspace-experimental")]
                target,
                result: rx,
            });
            certify_print(s);
            s.notice = "Rendering Plucked String…".into();
            s.pending = 6;
        }
        Err(e) => s.notice = e.to_string(),
    }
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let changed = sync(s);
    let changed = refresh_audition(s) || changed;
    let Some(job) = &s.native.job else {
        return changed;
    };
    match job.result.try_recv() {
        Err(mpsc::TryRecvError::Empty) => {
            tx.wake_after(Duration::from_millis(16));
            return changed;
        }
        Err(_) => s.notice = "Print worker stopped · edit preserved".into(),
        Ok(Err(e)) => s.notice = e.to_string(),
        Ok(Ok(job)) => {
            s.run(|ctl| ctl.commit_manifold_print(job).map(drop));
            if s.notice.is_empty() {
                s.notice = "Printed · play through the mixer or restore the notes to edit".into();
            }
        }
    }
    s.native.job = None;
    // Workspace polling precedes this worker handoff. Publish the resulting
    // score or print on this same redraw, including with transport stopped.
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::mounted(s, crate::workspace::Panel::Strings) {
        workspace_sync(s);
    }
    certify_print(s);
    true
}

pub fn view(s: &Studio, cx: &mut Cx<Studio>, p: &Palette, w: f32, h: f32) -> Option<El> {
    if s.page != Page::Notes {
        return None;
    }
    if draft_pending(s) && draft_owner(s).is_none() {
        let scope = (
            s.session_id,
            s.native.generation,
            s.song.ctl.document_revision(),
        );
        return Some(
            col()
                .size(w, h)
                .key(format!("strings-unavailable-{scope:?}"))
                .child(p.label(
                    "Strings track unavailable · the draft has not been applied",
                    13.,
                    600.,
                    p.ink,
                ))
                .child(p.control(
                    "part-discard-unavailable",
                    "Discard Strings draft",
                    192.,
                    false,
                    move |s| {
                        if scope
                            == (
                                s.session_id,
                                s.native.generation,
                                s.song.ctl.document_revision(),
                            )
                            && draft_pending(s)
                            && draft_owner(s).is_none()
                        {
                            ui::dispatch(s, ui::Action::Cancel);
                            s.notice = "Strings draft discarded".into();
                        }
                    },
                )),
        );
    }
    notes_view(s, Some(cx), p, w, h)
}

fn separate_midi(
    s: &mut Studio,
    snapshot: &std::sync::Arc<rizz_core::Document>,
    revision: u64,
    id: TrackId,
    owner: DeviceId,
) {
    // Undo can return to the same Arc. A late click must not fork history
    // with another new track and discard the original repair's redo entry.
    if s.song.ctl.document_revision() != revision
        || s.song
            .doc()
            .tracks()
            .get(s.track)
            .is_none_or(|t| t.id() != id)
    {
        s.notice = "Strings selection changed".into();
        return;
    }
    if !crate::tracks::can_create(s) {
        return;
    }
    if s.native.job.is_some() || draft_pending(s) {
        s.notice = "Finish the Strings edit or print first".into();
        return;
    }
    let lane = s.track;
    s.run(|ctl| ctl.separate_manifold_midi(snapshot, id, owner));
    if !s.notice.is_empty() {
        return;
    }
    // Studio normally follows a moved clip. Return to the repaired instrument.
    crate::forge::track_added(s);
    s.select_track(lane);
    s.native.tone = false;
    s.notice = "MIDI moved to a new track · Strings ready to edit".into();
    sync(s);
}

// Use the already inspected binding rather than decoding the part on every
// keyboard poll. A missing backing clip does not make a print editable.
pub(crate) fn previewable(s: &Studio) -> bool {
    s.native.job.is_none()
        && !s.native.printed
        && s.native.bound.is_some_and(|(id, _, revision)| {
            revision == s.song.ctl.document_revision()
                && s.song.doc().tracks().get(s.track).is_some_and(|track| {
                    track.id() == id
                        && track.clips().is_empty()
                        && crate::typing::native_candidate(track)
                })
        })
}

#[cfg(feature = "workspace-experimental")]
pub(crate) fn workspace_preview(s: &Studio) -> bool {
    use crate::workspace::{self, Panel};
    (workspace::mounted(s, Panel::Strings) || workspace::mounted(s, Panel::Notes)) && previewable(s)
}

/// Each newly installed monitor starts with applied values. Queue the current
/// draft before typing replays the attacks collected during preparation.
pub(crate) fn start_audition(s: &mut Studio) {
    s.native.audition = None;
    refresh_audition(s);
}

fn refresh_audition(s: &mut Studio) -> bool {
    if !previewable(s) || !crate::typing::ready(s) {
        return s.native.audition.take().is_some();
    }
    let pending = s.native.panel.as_ref().and_then(|panel| {
        let e = panel.editor.as_ref()?;
        let instance = panel.instance(e.instance)?;
        (!e.stale && !e.descriptor_mismatch && e.dirty(instance)).then_some((panel, e.draft))
    });
    // Cancel may remove the editor entirely. Restore the applied sound once,
    // even if the previous draft update failed after an earlier successful one.
    let Some((panel, draft)) = pending else {
        if s.native.audition.take().is_none() {
            return false;
        }
        if let Some((id, part)) = selected(s)
            && s.native.bound == Some((id, part.instance(), s.song.ctl.document_revision()))
            && let Err(err) = s.song.ctl.update_manifold_preview(&part)
        {
            crate::typing::cancel(s);
            s.notice = format!("Preview reset failed · play again · {err}");
        }
        return true;
    };
    if s.native.audition.is_some_and(|(last, _)| last == draft) {
        return false;
    }
    let Some((id, part)) = selected(s) else {
        return false;
    };
    if s.native.bound != Some((id, part.instance(), s.song.ctl.document_revision())) {
        return false;
    }
    let compatible = patch_attack(panel, draft, part.attack()) == part.attack();
    let state = if compatible {
        let [
            decay,
            brightness,
            pick_position,
            stiffness,
            bow_pressure,
            stereo_width,
            level,
        ] = draft;
        part.with_preview_values(Values {
            decay,
            brightness,
            pick_position,
            stiffness,
            bow_pressure,
            stereo_width,
            level,
        })
    } else {
        part
    };
    let result = s.song.ctl.update_manifold_preview(&state);
    s.native.audition = Some((draft, compatible && result.is_ok()));
    if let Err(err) = result {
        s.notice = format!("Preview update failed · draft preserved · {err}");
    } else if !compatible {
        s.notice = "Apply to change the preview attack".into();
    }
    true
}

fn audition_step(s: &mut Studio, digit: &str, shift: bool) -> bool {
    let Some(c) = digit.chars().next().filter(|_| digit.len() == 1) else {
        return false;
    };
    let Some(param) = "1234567".find(c).or_else(|| "!@#$%^&".find(c)) else {
        return false;
    };
    let Some(e) = s.native.panel.as_ref().and_then(|p| p.editor.as_ref()) else {
        return false;
    };
    if e.stale || e.descriptor_mismatch || e.pending_switch.is_some() || e.entry.is_some() {
        return false;
    }
    let p = &ui::descriptor::PARAMS[param];
    let down = shift || !c.is_ascii_digit();
    let value = p.clamp(e.draft[param] + if down { -p.step } else { p.step });
    ui::dispatch(s, ui::Action::SetExact { param, value });
    #[cfg(feature = "workspace-experimental")]
    strings::project(s, false);
    s.notice = format!("{} · {} · draft", p.label, p.readout(value));
    refresh_audition(s);
    true
}

fn preview_keys(s: &Studio, key: &'static str, width: f32) -> El {
    let t = s.direction().tokens();
    let mut caption = crate::typing::strings_keys(s);
    if crate::typing::ready(s) && caption.contains("held ") {
        caption.push_str(" · 1–7 + · Shift −");
    }
    rune::el()
        .key(key)
        .role("button")
        .label(format!("Strings preview: {caption}"))
        .help("Hold letters for C4–C5. 1–7 raise decay, brightness, pick, stiffness, pressure, width, level; Shift lowers. Reattack to hear note-start changes. Apply to switch attack. Left/Right bend; Down centers. Dry preview only.")
        .size(width, 28.)
        .center()
        .radius(4.)
        .fill(t.raised)
        .border(1., t.stroke)
        .hover_border(t.accent)
        .focus_ring(2., 1., t.accent)
        .focusable(true)
        .press_on_return()
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            use rizzdaw_rune::controller::monitor::Input;
            use rune::Key;
            if ev.mods.ctrl || ev.mods.cmd || ev.mods.alt || ev.mods.logo
                || !tx.focus_within(key) || !previewable(s) || !crate::typing::ready(s)
            {
                return false;
            }
            if let Key::Text(digit) = &ev.key {
                return audition_step(s, digit, ev.mods.shift);
            }
            if ev.mods.shift { return false; }
            let (value, message) = match ev.key {
                Key::Left => (-0.5, "Strings preview · −1 semitone"),
                Key::Right => (0.5, "Strings preview · +1 semitone"),
                Key::Down => (0., "Strings preview · pitch centered"),
                _ => return false,
            };
            if !tx.key_repeat() {
                s.notice = message.into();
                crate::typing::send(s, &[Input::Bend { sample: 0, value }]);
            }
            true
        })
        .on_press(move |_: &mut Studio, tx: &mut Tx| tx.focus(key, true))
        .child(rune::text(caption).key(format!("{key}-map")).font(rizzdaw_rune::design::CAPTION).color(t.accent))
}

/// Compose's Piano Roll and the standalone Notes page edit the same native
/// score. Only the standalone page embeds the full instrument panel.
pub(super) fn notes_view(
    s: &Studio,
    cx: Option<&mut Cx<Studio>>,
    p: &Palette,
    w: f32,
    h: f32,
) -> Option<El> {
    let track = s.song.doc().tracks().get(s.track)?;
    if !crate::typing::native_candidate(track) {
        return None;
    }
    let u = p.scale;
    let mut root = col()
        .size(w, h)
        .fill(p.bg)
        .padding(14. * u)
        .gap(8. * u)
        .scroll(ScrollSpec::default());
    let Some((id, state)) = selected(s) else {
        return Some(root.child(p.label(
            "Manifold unavailable · stored part preserved",
            15.,
            650.,
            p.dim,
        )));
    };
    let owner = state.instance();
    let target = PartTarget::capture(s, id, owner);
    // Rune resolves a held press by path on release. Keep the public control
    // keys, but don't transfer that press to a replacement row's new handler.
    let scope = format!("part-{}-{}-{id}-{owner}", target.session, target.revision);
    let printed = state.has_backing();
    let snapshot = s.song.doc().clone();
    if !printed && !track.clips().is_empty() {
        // Generic MIDI, imports and arrangement moves are never dry prints.
        // Do not send any of them to restore_manifold_part or drop their edits.
        let mut conflict = root.key("part-occupied").child(p.label(
            "Strings needs a clear track to print. Move the existing clips in Arrange.",
            13.,
            600.,
            p.accent,
        ));
        if let [clip] = track.clips()
            && let Ok(grid) = crate::Controller::editable_midi_grid(track, clip)
        {
            let repair = p.control(
                "part-separate-midi",
                "Move MIDI to new track",
                196.,
                false,
                move |s| separate_midi(s, &snapshot, target.revision, id, owner),
            );
            conflict = conflict.child(p.label(
                format!("MIDI clip · {} notes. Moving preserves the clip and timing. Mix and effects stay on Strings.", grid.notes.len()),
                12., 550., p.dim,
            )).child(row().key(format!("{scope}-repair")).child(repair));
        }
        return Some(
            conflict.child(p.control("part-arrange", "Arrange", 94., false, |s| {
                s.switch(Page::Arrange)
            })),
        );
    }
    let mut actions = row().key(format!("{scope}-actions")).gap(6. * u).center_y();
    if cx.is_some() {
        actions = actions
            .child(p.control("part-grid", "Notes", 84., !s.native.tone, |s| {
                s.native.tone = false
            }))
            .child(
                p.control("part-tone", "Instrument", 114., s.native.tone, |s| {
                    if draft_pending(s) && draft_owner(s) != Some(s.track) {
                        reveal_draft(s);
                        s.notice =
                            "Strings: Apply or Cancel this draft before changing instruments"
                                .into();
                        return;
                    }
                    s.native.tone = true;
                    // Grid gestures can advance the revision between timer ticks.
                    // Resolve the editor on this press, before drawing its controls.
                    sync(s);
                }),
            );
    }
    actions = actions.child(if printed {
        p.control("part-restore", "Restore notes", 148., false, move |s| {
            target.restore(s, &snapshot);
        })
    } else {
        let label = if s.native.job.is_some() {
            "Printing…"
        } else {
            "Print to track"
        };
        match print_offer(s) {
            Ok(target) => p
                .control("part-print", label, 148., false, move |s| {
                    request_print(s, target)
                })
                .help("Print the applied Strings part to this track"),
            Err(reason) => p
                .control("part-print", label, 148., false, |_| {})
                .disabled(true)
                .help(format!("Print unavailable: {reason}")),
        }
    });
    actions = actions.child(p.control("part-arrange", "Arrange", 94., false, |s| {
        s.switch(Page::Arrange)
    }));
    root = root.child(actions);
    if !printed {
        let bowed = state.attack() == Attack::Bow;
        let hint = match (bowed, state.base().bow_pressure > 0.) {
            (true, false) => "Silent · raise Bow pressure",
            (true, true) => "Velocity controls pressure · bow preview and print −12 dB",
            (false, true) => "Pluck + bow · set pressure to zero for pluck only",
            (false, false) => "Plucked attack",
        };
        root = root.child(
            row()
                .key(format!("{scope}-attack"))
                .gap(6. * u)
                .center_y()
                .child(p.control("part-pluck", "Pluck", 82., !bowed, move |s| {
                    choose_attack(s, target, Attack::Pluck)
                }))
                .child(p.control("part-bow", "Bow", 72., bowed, move |s| {
                    choose_attack(s, target, Attack::Bow)
                }))
                .child(p.label(hint, 12., 550., p.dim)),
        );
    }
    if printed {
        let status = if state.backing_current(s.song.doc(), s.song.ctl.render_rate()) {
            "Printed audio · Play through track FX · Restore notes to edit the score"
        } else {
            "Backing has changed · check timing and media"
        };
        root = root.child(p.label(status, 13., 600., p.accent));
    } else if s.native.job.is_some() {
        root = root.child(p.label("Printing Strings…", 13., 600., p.accent));
    } else {
        let route = if draft_pending(s) {
            "Dry draft preview · Apply to save or change attack"
        } else {
            "Print the score for playback, track FX and export"
        };
        root = root.child(
            row()
                .center_y()
                .gap(8. * u)
                .child(preview_keys(s, "part-keys", 294.))
                .child(p.label(route, 12., 600., p.accent)),
        );
    }
    if s.native.tone
        && !printed
        && let Some(cx) = cx
        && s.native.bound == Some((id, owner, s.song.ctl.document_revision()))
        && s.native.panel.is_some()
    {
        return Some(root.child(ui::panel::view(s, cx, s.direction().tokens(), w < 920. * u)));
    }
    let bar = s.native.bar;
    let octave = s.native.octave;
    root = root.child(
        row()
            .gap(6. * u)
            .center_y()
            .child(p.control("part-back", "‹ Bar", 64., false, |s| {
                s.native.bar = (s.native.bar - 1).max(0)
            }))
            .child(p.label(format!("Bar {}", bar + 1), 14., 700., p.ink))
            .child(p.control("part-next", "Bar ›", 64., false, |s| {
                s.native.bar = (s.native.bar + 1).min(255)
            }))
            .child(p.control("part-down", "Oct −", 72., false, |s| {
                s.native.octave = (s.native.octave - 1).max(-3)
            }))
            .child(p.control("part-up", "Oct +", 72., false, |s| {
                s.native.octave = (s.native.octave + 1).min(3)
            }))
            .child(p.label(format!("{} notes", state.notes().len()), 13., 500., p.dim)),
    );
    // Keep focus on a stable grid across edits; the revision-scoped rows
    // still retire pointer presses when their displayed score is replaced.
    let activate = move |s: &mut Studio, i: usize, j: usize| {
        if (s.native.bar, s.native.octave) != (bar, octave) {
            return;
        }
        s.native.cursor = (i, j);
        if printed {
            s.notice = "Restore notes before editing".into();
        } else if print_pending(s) {
            s.notice = "Wait for the Strings print to finish".into();
        } else if draft_pending(s) {
            s.notice = "Apply or cancel the Strings draft before editing the score".into();
        } else {
            let tick = bar * BAR + j as i64 * STEP;
            if i < 13 {
                toggle(s, target, tick, (72 + 12 * octave - i as i32) as u8);
            } else {
                lane(s, target, i == 14, tick);
            }
        }
    };
    let (r, c) = s.native.cursor;
    let mut grid = col()
        .key("part-score")
        .role("grid")
        .label(format!(
            "Strings score, bar {}. Arrows move between pitches, lanes and steps. {}",
            bar + 1,
            if printed {
                "Printed, read only. Restore notes to edit."
            } else {
                "Enter toggles a note or cycles a lane value."
            }
        ))
        .row_count(15)
        .column_count(16)
        .active_descendant(format!("part-{r}-{c}"))
        .focusable(true)
        .gap(8. * u)
        // The grid owns keyboard focus even when clicking a nonfocusable
        // cell replaces its revision-scoped row.
        .on_key(move |s: &mut Studio, event, tx| {
            use rune::Key;
            if tx.text_focused()
                || event.mods.ctrl
                || event.mods.cmd
                || event.mods.alt
                || event.mods.logo
            {
                return false;
            }
            let (r, c) = s.native.cursor;
            let (r, c) = match event.key {
                Key::Left => (r, c.saturating_sub(1)),
                Key::Right => (r, (c + 1).min(15)),
                Key::Up => (r.saturating_sub(1), c),
                Key::Down => ((r + 1).min(14), c),
                Key::Enter => {
                    if !tx.key_repeat() {
                        activate(s, r, c);
                    }
                    (r, c)
                }
                _ => return false,
            };
            s.native.cursor = (r, c);
            tx.scroll_into_view(format!("part-{r}-{c}"));
            tx.instant();
            true
        });
    let cell = ((w / u - 142.) / 16.).clamp(20., 90.);
    for i in 0..15 {
        let pitch = 72 + 12 * octave - i as i32;
        let key = pitch as u8;
        let name = match i {
            13 => "Brightness".to_string(),
            14 => "Decay · s".to_string(),
            _ => format!(
                "{}{}",
                [
                    "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"
                ][(pitch % 12) as usize],
                pitch / 12 - 1
            ),
        };
        let mut strip = row()
            .key(format!("{scope}-row-{bar}-{octave}-{i}"))
            .center_y()
            .gap(2. * u)
            .child(p.label(name.clone(), 12., 600., p.dim).w(92. * u));
        for j in 0..16 {
            let tick = bar * BAR + j as i64 * STEP;
            let (active, label) = if i < 13 {
                let on = state
                    .notes()
                    .iter()
                    .any(|n| n.start == tick && n.key == key && n.channel == 0);
                (
                    on,
                    if on {
                        "●".into()
                    } else if j % 4 == 0 {
                        format!("{}", 1 + j / 4)
                    } else {
                        "·".into()
                    },
                )
            } else {
                let lane = if i == 14 {
                    &state.lanes().decay
                } else {
                    &state.lanes().brightness
                };
                match lane.iter().find(|v| v.tick == tick) {
                    Some(v) => (true, format!("{}", v.value)),
                    None => (false, "·".into()),
                }
            };
            let description = match (active, i) {
                (false, _) => "empty".into(),
                (true, 13) => format!("value {label}"),
                (true, 14) => format!("value {label} seconds"),
                (true, _) => "note on".into(),
            };
            let focused = (i, j) == (r, c);
            let mut button = p
                .control(&format!("part-{i}-{j}"), &label, cell, active, move |s| {
                    activate(s, i, j)
                })
                .role("gridcell")
                .row_index(i + 1)
                .column_index(j + 1)
                .focusable(false)
                .focus_selected(focused)
                .label(format!("{name}, step {}, {description}", j + 1));
            if focused {
                button = button.focus_ring_for("part-score", 2., 1., p.ink);
            }
            strip = strip.child(button);
        }
        grid = grid.child(strip);
    }
    root = root.child(grid);
    let instructions = if printed {
        "Printed score · read only. Restore notes before editing steps or lanes."
    } else {
        "Arrows move · Enter or click toggles a sixteenth note or cycles a lane value, then clears it."
    };
    Some(root.child(p.label(instructions, 12., 500., p.dim)))
}
