//! Studio host for the responsive EQ. Only the visible-panel poll schedules work. The
//! view and event handlers consume a revision-pinned static response.

use crate::workspace_ui::eq::{self, EqBand, EqDrag, EqHost, EqIntent, EqModel, EqSize, EqUi};
use crate::{Studio, eq_response};
use rizz_core::{BuiltinKind, DeviceId, DeviceKind, DeviceSlot, ProjectId, TrackId};
use rizz_dsp::{FilterMode, equalizer};
use rune::{Cx, El, Tx, col, row, text};
use std::sync::{Arc, mpsc};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    session: ProjectId,
    track: Option<TrackId>,
    device: Option<DeviceId>,
    revision: u64,
    rate: u32,
}

impl Stamp {
    fn read(s: &Studio) -> Self {
        Self {
            session: s.session_id,
            track: s
                .eq_panel
                .pin
                .map(|(track, _)| track)
                .or_else(|| s.song.doc().tracks().get(s.track).map(|t| t.id())),
            device: s.eq_panel.pin.map(|(_, device)| device),
            revision: s.song.ctl.document_revision(),
            rate: s.song.ctl.render_rate(),
        }
    }
}

struct Gesture {
    id: u64,
    band: String,
    index: usize,
    values: [Option<f32>; 3],
}

type Curve = Vec<(f32, f32)>;

/// One bounded worker for the duration of a drag. The poll submits only
/// the most recent position, and the view never borrows a stale curve.
struct Preview {
    request: mpsc::SyncSender<EqDrag>,
    result: mpsc::Receiver<Option<Curve>>,
    sent: Option<EqDrag>,
    ready: Option<Curve>,
}

impl Preview {
    fn start(slot: &DeviceSlot, rate: u32, index: usize) -> Option<Self> {
        let mut bands = equalizer::bands(|_, desc| slot.params().get(desc.key));
        let (request, rx) = mpsc::sync_channel::<EqDrag>(1);
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("eq-preview".into())
            .spawn(move || {
                while let Ok(d) = rx.recv() {
                    let b = &mut bands[index];
                    b.hz = d.freq;
                    b.db = d.gain;
                    b.q = d.q;
                    if tx.send(eq_response::sample(&bands, true, rate)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            request,
            result,
            sent: None,
            ready: None,
        })
    }
}

#[derive(Default)]
pub(crate) struct State {
    // A pin is session-local. Never retarget to the first device when the
    // original insert is bypassed, reordered or removed.
    pin: Option<(TrackId, DeviceId)>,
    ui: EqUi,
    gesture: Option<Gesture>,
    stamp: Option<Stamp>,
    slot: Option<Arc<DeviceSlot>>,
    model: Option<EqModel>,
    job: Option<(Stamp, mpsc::Receiver<Option<EqModel>>)>,
    preview: Option<Preview>,
    failed: bool,
}

fn target(s: &Studio) -> Option<Arc<DeviceSlot>> {
    let stamp = Stamp::read(s);
    let track = s.song.doc().track(stamp.track?)?;
    rizz_engine::freeze::ensure_editable(track).ok()?;
    if s.song.ctl.track_locked(track.id()).unwrap_or(true) {
        return None;
    }
    track
        .devices()
        .iter()
        .find(|slot| stamp.device.is_none_or(|id| slot.id() == id) && available(slot))
        .cloned()
}

fn available(slot: &DeviceSlot) -> bool {
    slot.enabled() && matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Equalizer))
}

fn bind(s: &mut Studio, stamp: Stamp, pin: Option<(TrackId, DeviceId)>) {
    if stamp != Stamp::read(s) || s.eq_panel.pin == pin {
        return;
    }
    interrupt(s);
    s.eq_panel.pin = pin;
    update(s, false);
}

fn header(s: &Studio, stamp: Stamp) -> El {
    use crate::design::CAPTION;
    let t = s.direction().tokens();
    let track = stamp.track.and_then(|id| s.song.doc().track(id));
    let pinned = stamp.device.is_some();
    let slot = s
        .eq_panel
        .slot
        .as_ref()
        .filter(|_| s.eq_panel.stamp == Some(stamp));
    let here = slot.map(|slot| slot.id()).or(stamp.device);
    let target = stamp.track.zip(here);
    let mut index = None;
    let mut next = None;
    if let (Some(track), Some(id)) = (track, here) {
        index = track.devices().iter().position(|slot| slot.id() == id);
        let start = index.map_or(0, |i| i + 1);
        next = track.devices()[start..]
            .iter()
            .chain(&track.devices()[..start])
            .find(|d| d.id() != id && available(d))
            .map(|d| (track.id(), d.id()));
    }
    let label = track.map_or_else(
        || "No track".to_string(),
        |track| {
            let name = track.name().chars().take(18).collect::<String>();
            index.map_or(name.clone(), |i| format!("{name} · #{}", i + 1))
        },
    );
    let button = |key: &'static str,
                  title: &'static str,
                  enabled: bool,
                  pin: Option<(TrackId, DeviceId)>| {
        t.interactive(
            row()
                .key(key)
                .role("button")
                .label(title)
                .size(70., 20.)
                .center()
                .radius(t.control_radius)
                .fill(t.raised)
                .child(text(title).font(CAPTION).color(if enabled {
                    t.accent
                } else {
                    t.secondary
                })),
        )
        .press_on_return()
        .on_press(move |s: &mut Studio| bind(s, stamp, pin))
        .disabled(!enabled)
    };
    row()
        .h(20.)
        .gap(8.)
        .center_y()
        .child(button(
            "eq-follow",
            if pinned { "Follow" } else { "Pin EQ" },
            pinned || target.is_some(),
            if pinned { None } else { target },
        ))
        .child(
            button("eq-cycle", "Next EQ", next.is_some(), next)
                .help("Pin the next enabled EQ on this track"),
        )
        .child(text(label).font(CAPTION).color(t.text))
        .child(
            text("Static EQ · Drag Hz / gain · Shift-drag Q · Enter Hz")
                .font(CAPTION)
                .color(t.secondary),
        )
}

fn build(stamp: Stamp, slot: &DeviceSlot) -> Option<EqModel> {
    let response = eq_response::compute(slot, stamp.rate)?;
    let key = format!("{}-{}-{}", stamp.session, slot.id(), stamp.rate);
    let settings = equalizer::bands(|_, d| slot.params().get(d.key));
    let solo = settings.iter().any(|b| b.enabled && b.solo);
    let mut bands = Vec::with_capacity(settings.len());
    for (index, b) in settings.iter().enumerate() {
        let row = &equalizer::ROWS[index];
        let max_hz = row[2].max.min(stamp.rate as f32 * 0.5);
        // Preserve the stored gain when switching mode. A pass/notch band
        // and the solo audition path have no audible gain axis.
        let (mode, has_gain) = match b.mode {
            FilterMode::HighPass => (" HP", false),
            FilterMode::LowPass => (" LP", false),
            FilterMode::Notch => (" notch", false),
            FilterMode::BandPass => (" BP", false),
            FilterMode::Peak | FilterMode::LowShelf | FilterMode::HighShelf => ("", true),
        };
        let gain_capable = b.enabled && !solo && has_gain;
        let suffix = if !b.enabled {
            " off"
        } else if solo {
            if b.solo { " solo" } else { " muted" }
        } else {
            mode
        };
        bands.push(EqBand {
            key: format!("{key}:{index}"),
            label: format!("B{}{suffix}", index + 1),
            freq_hz: b.hz.clamp(row[2].min, max_hz),
            editable: b.enabled && !solo,
            gain_capable,
            gain_db: if gain_capable { b.db } else { 0.0 },
            q: b.q,
            min_freq_hz: Some(row[2].min),
            max_freq_hz: Some(max_hz),
            min_gain_db: row[3].min,
            max_gain_db: row[3].max,
            min_q: row[4].min,
            max_q: row[4].max,
        });
    }
    Some(EqModel {
        key,
        bands,
        response,
        sample_rate: stamp.rate as f32,
        revision: stamp.revision,
    })
}

fn update(s: &mut Studio, capture: bool) -> bool {
    let stamp = Stamp::read(s);
    let mut changed = s.eq_panel.stamp != Some(stamp);
    if changed {
        let slot = target(s);
        let unknown = slot.as_ref().is_some_and(|slot| {
            s.song
                .ctl
                .extensions()
                .params
                .get(&slot.id())
                .is_some_and(|raw| equalizer::params().iter().any(|d| raw.contains_key(d.key)))
        });
        let state = &mut s.eq_panel;
        let selected = state.ui.selected.take().filter(|_| {
            state
                .stamp
                .is_some_and(|old| old.session == stamp.session && old.rate == stamp.rate)
                && slot
                    .as_ref()
                    .zip(state.slot.as_ref())
                    .is_some_and(|(a, b)| a.id() == b.id())
        });
        state.ui = EqUi::default();
        state.ui.selected = selected;
        state.gesture = None;
        state.preview = None;
        state.failed = unknown;
        // Unrelated document edits often retain the same immutable slot.
        if !unknown
            && state.stamp.is_some_and(|old| {
                old.session == stamp.session && old.track == stamp.track && old.rate == stamp.rate
            })
            && slot
                .as_ref()
                .zip(state.slot.as_ref())
                .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
        {
            if let Some(model) = &mut state.model {
                model.revision = stamp.revision;
            }
        } else {
            state.model = None;
        }
        state.slot = slot;
        state.stamp = Some(stamp);
    }

    let state = &mut s.eq_panel;
    // A changed selection replaces the requested target, never queues a
    // second job. Drain even stale completions before admitting a new one.
    loop {
        if let Some((requested, rx)) = &state.job {
            let result = if capture {
                rx.recv().ok().flatten()
            } else {
                match rx.try_recv() {
                    Ok(model) => model,
                    Err(mpsc::TryRecvError::Empty) => return changed,
                    Err(mpsc::TryRecvError::Disconnected) => None,
                }
            };
            if *requested == stamp {
                state.failed = result.is_none();
                state.model = result;
                changed = true;
            }
            state.job = None;
        }
        let Some(slot) = &state.slot else {
            return changed;
        };
        if state.model.is_some() || state.failed {
            return changed;
        }
        let slot = Arc::clone(slot);
        let (tx, rx) = mpsc::sync_channel(1);
        if std::thread::Builder::new()
            .name("eq-response".into())
            .spawn(move || {
                let _ = tx.send(build(stamp, &slot));
            })
            .is_err()
        {
            state.failed = true;
            return true;
        }
        state.job = Some((stamp, rx));
        if !capture {
            return changed;
        }
    }
}

fn preview(state: &mut State, tx: &mut Tx) -> bool {
    let (Some(drag), Some(gesture), Some(slot), Some(stamp)) =
        (&state.ui.drag, &state.gesture, &state.slot, state.stamp)
    else {
        state.preview = None;
        return false;
    };
    if drag.freq == drag.start_freq && drag.gain == drag.start_gain && drag.q == drag.start_q {
        return false;
    }
    if state.preview.is_none() {
        state.preview = Preview::start(slot, stamp.rate, gesture.index);
    }
    let Some(worker) = &mut state.preview else {
        return false;
    };
    if worker.sent.is_some() && worker.ready.is_none() {
        match worker.result.try_recv() {
            Ok(Some(curve)) => {
                worker.ready = Some(curve);
                if worker.sent.as_ref() == Some(drag) {
                    return true;
                }
            }
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(std::time::Duration::from_millis(16));
                return false;
            }
            _ => {
                state.preview = None;
                return false;
            }
        }
    }
    if worker.sent.as_ref() != Some(drag) && worker.request.try_send(drag.clone()).is_ok() {
        worker.sent = Some(drag.clone());
        worker.ready = None;
        tx.wake_after(std::time::Duration::from_millis(16));
    }
    false
}

/// Call from the existing poll only while mounted and visible.
pub(crate) fn sync(s: &mut Studio, tx: &mut Tx) -> bool {
    let mut changed = update(s, false);
    changed |= preview(&mut s.eq_panel, tx);
    if s.eq_panel.job.is_some() {
        tx.wake_after(std::time::Duration::from_millis(16));
    }
    if changed {
        tx.invalidate_memos_by_prefix("eq-panel");
        tx.instant();
    }
    changed
}

pub(crate) fn interrupt(s: &mut Studio) {
    let state = &mut s.eq_panel;
    state.ui.drag = None;
    state.ui.entry = None;
    state.ui.entry_revision = None;
    state.ui.entry_error = None;
    state.gesture = None;
    state.preview = None;
}

/// Blocking scene setup only. Never call from a live poll, view or callback.
pub(crate) fn prepare_capture(s: &mut Studio) {
    update(s, true);
}

impl EqHost for Studio {
    fn eq_ui(&self) -> &EqUi {
        &self.eq_panel.ui
    }
    fn eq_ui_mut(&mut self) -> &mut EqUi {
        &mut self.eq_panel.ui
    }
    fn eq_model(&self, key: &str) -> Option<&EqModel> {
        self.eq_panel
            .model
            .as_ref()
            .filter(|model| model.key == key && self.eq_panel.stamp == Some(Stamp::read(self)))
    }
    fn eq_preview(&self, drag: &EqDrag) -> Option<&[(f32, f32)]> {
        let worker = self.eq_panel.preview.as_ref()?;
        if worker.sent.as_ref() != Some(drag) {
            return None;
        }
        worker.ready.as_deref()
    }

    fn emit_eq(&mut self, intent: EqIntent) {
        let stamp = Stamp::read(self);
        let state = &mut self.eq_panel;
        if state.stamp != Some(stamp) {
            state.gesture = None;
            return;
        }
        let (Some(track), Some(slot), Some(model)) = (stamp.track, &state.slot, &state.model)
        else {
            return;
        };
        let (band, id, edit) = match intent {
            EqIntent::BeginGesture { band, gesture_id } => {
                state.gesture = None;
                state.preview = None;
                if let Some(index) = model.bands.iter().position(|b| b.key == band && b.editable) {
                    state.gesture = Some(Gesture {
                        id: gesture_id,
                        band,
                        index,
                        values: [None; 3],
                    });
                }
                return;
            }
            EqIntent::SetFreq {
                band,
                hz,
                gesture_id,
            } => (band, gesture_id, Some((0, hz))),
            EqIntent::SetGain {
                band,
                db,
                gesture_id,
            } => (band, gesture_id, Some((1, db))),
            EqIntent::SetQ {
                band,
                q,
                gesture_id,
            } => (band, gesture_id, Some((2, q))),
            EqIntent::EndGesture { band, gesture_id } => {
                state.preview = None;
                (band, gesture_id, None)
            }
        };
        let Some(mut gesture) = state.gesture.take() else {
            return;
        };
        if gesture.id != id || gesture.band != band {
            return;
        }
        if let Some((axis, value)) = edit {
            gesture.values[axis] = Some(value);
            state.gesture = Some(gesture);
        } else if gesture.values.iter().any(Option::is_some) {
            let device = slot.id();
            if crate::forge::pending(self) {
                self.notice = "Apply or cancel the Forge draft before editing EQ".into();
                return;
            }
            // Only End writes. Cancel emits no values and leaves no open
            // controller gesture, no partial edit, and no undo entry.
            self.run(|ctl| {
                ctl.set_eq_band(track, device, stamp.revision, gesture.index, gesture.values)
            });
        }
    }
}

fn canvas_size(w: f32, h: f32) -> EqSize {
    let width = w.clamp(EqSize::MINIMUM.width, EqSize::EXPANDED.width);
    // UIW14 wraps every 220 pt. Reserve caption, exact input and its error
    // line in addition to 16 pt + 4 pt spacing per row. Enter never shifts
    // the graph under an in-progress pointer gesture.
    let columns = (width / 220.).floor().max(1.) as usize;
    let rows = equalizer::BANDS.div_ceil(columns);
    let height =
        (h - 66. - 20. * rows as f32).clamp(EqSize::MINIMUM.height, EqSize::EXPANDED.height);
    EqSize { width, height }
}

pub(crate) fn view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let t = s.direction().tokens();
    let state = &s.eq_panel;
    let mut panel = col()
        .key("eq-panel")
        .size(w, h)
        .scroll(rune::ScrollSpec::default());
    let stamp = Stamp::read(s);
    let current = state.stamp == Some(stamp);
    panel = panel.child(header(s, stamp));
    if current && let Some(model) = &state.model {
        let size = canvas_size(w, h.max(330.));
        let content = eq::view_sized(s, cx, t, model, size)
            .w(size.width)
            .min_w(size.width)
            .min_h(size.height);
        return panel.child(if w < size.width {
            row().w(w).scroll_x().child(content)
        } else {
            content
        });
    }
    let status = if current && state.failed {
        "EQ response unavailable"
    } else if current && state.slot.is_none() && state.pin.is_some() {
        "Pinned EQ unavailable · choose Follow to use the selected track"
    } else if current && state.slot.is_none() {
        "Select an editable track with an enabled Equalizer"
    } else {
        "Preparing EQ response…"
    };
    panel.child(text(status).font(crate::design::CAPTION).color(t.secondary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq::{EqAction, EqParam, dispatch_eq};
    use rizz_core::edit::DeviceTarget;
    use rune::{Env, Mods, PhysicalInput, Runtime};

    fn fixture() -> anyhow::Result<Studio> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::score::Score::load(&path, true)?);
        for index in [0, 1] {
            let id = s.song.doc().tracks()[index].id();
            s.song
                .ctl
                .insert_builtin(DeviceTarget::Track(id), 0, BuiltinKind::Equalizer)?;
        }
        s.track = 0;
        Ok(s)
    }

    #[test]
    fn pinned_second_insert_survives_selection_and_never_writes_its_neighbor() -> anyhow::Result<()>
    {
        let mut s = fixture()?;
        let id = s.song.doc().tracks()[0].id();
        s.song
            .ctl
            .insert_builtin(DeviceTarget::Track(id), 1, BuiltinKind::Equalizer)?;
        prepare_capture(&mut s);
        let before = s.song.doc().clone();
        let second = before.tracks()[0].devices()[1].id();
        let old = Stamp::read(&s);
        bind(&mut s, old, Some((id, second)));
        s.track = 1;
        prepare_capture(&mut s);
        assert_eq!(s.eq_panel.slot.as_ref().unwrap().id(), second);
        bind(&mut s, old, None);
        assert_eq!(s.eq_panel.pin, Some((id, second)));
        let rev = s.song.ctl.document_revision();
        s.song
            .ctl
            .set_eq_band(id, second, rev, 4, [Some(800.), None, None])?;
        let chain = s.song.doc().tracks()[0].devices();
        assert!(Arc::ptr_eq(&chain[0], &before.tracks()[0].devices()[0]));
        assert_eq!(chain[1].params().get("band5_freq_hz"), Some(800.));
        assert!(s.song.ctl.undo()?);
        let now = Stamp::read(&s);
        bind(&mut s, now, Some((id, DeviceId::new())));
        prepare_capture(&mut s);
        assert!(s.eq_panel.slot.is_none() && s.eq_panel.model.is_none());
        let now = Stamp::read(&s);
        bind(&mut s, now, None);
        prepare_capture(&mut s);
        assert_eq!(
            s.eq_panel.slot.as_ref().unwrap().id(),
            before.tracks()[1].devices()[0].id()
        );
        Ok(())
    }

    #[test]
    fn two_full_rows_and_shift_drag_at_scene_size() -> anyhow::Result<()> {
        let mut s = fixture()?;
        prepare_capture(&mut s);
        let model = s.eq_panel.model.as_ref().unwrap();
        let key = format!("wui-eq-{}-surface", model.key);
        let band = model.bands[5].key.clone();
        let q = model.bands[5].q;
        let before = s.song.doc().clone();
        let history = s.song.ctl.undo_stack().undo_len();
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| view(s, cx, 950., 366.),
            (950., 366.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.settle_all();
        let elements = rt.elements();
        let [_, top, width, height] = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
            .unwrap()
            .rect;
        assert!((width - 950.).abs() < 1. && (height - 260.).abs() < 1.);
        for tick in ["20 Hz", "100", "1k", "10k", "20k", "+18", "0 dB", "-18"] {
            assert!(
                elements.iter().any(|e| e.text.as_deref() == Some(tick)),
                "missing EQ axis label {tick}"
            );
        }
        let mut row_y = [0.; 2];
        let mut last_right = 0.;
        for i in 0..8 {
            let prefix = format!("B{} ", i + 1);
            let label = elements
                .iter()
                .find(|e| {
                    !e.exiting
                        && e.text.as_deref().is_some_and(|t| {
                            t.starts_with(&prefix) && t.contains("Hz") && t.contains("dB Q")
                        })
                })
                .unwrap_or_else(|| panic!("missing {prefix}readout"));
            let [x, y, w, h] = label.rect;
            assert!(
                w > 100.
                    && h > 0.
                    && x >= 0.
                    && x + w <= 950.5
                    && y >= top + height
                    && y + h <= 366.5,
                "clipped {prefix}{:?}",
                label.rect
            );
            if i % 4 == 0 {
                row_y[i / 4] = y;
            } else {
                assert!((y - row_y[i / 4]).abs() < 1. && x >= last_right);
            }
            last_right = x + w;
        }
        assert!(row_y[1] >= row_y[0] + 16.);

        // Off-centre click must not snap B6 to the pointer or create undo.
        let (x, y) = rt.find(&format!("{key}-handle-6")).unwrap();
        let x = x + 4.;
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.eq_ui().selected.as_ref(), Some(&band));
        rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
        rt.pointer_down(x, y);
        rt.pointer_move(x + 50., y - height / 4.);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.pointer_up(x + 50., y - height / 4.);
        rt.frame(0.016);
        let edited = rt.state.song.doc().tracks()[0].devices()[0].params();
        assert!(edited.get("band6_freq_hz").unwrap() > 2500.);
        assert!((edited.get("band6_q").unwrap() - 2. * q).abs() < 0.001);
        assert_eq!(edited.get("band6_gain_db"), None);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn preview_uses_other_bands_and_exact_entry_obeys_descriptor_maximum() -> anyhow::Result<()> {
        let mut s = fixture()?;
        let track = s.song.doc().tracks()[0].id();
        let device = s.song.doc().tracks()[0].devices()[0].id();
        s.song
            .ctl
            .set_builtin_param(DeviceTarget::Track(track), device, "band5_gain_db", 6.)?;
        prepare_capture(&mut s);
        let before = s.song.doc().clone();
        let model = s.eq_panel.model.as_ref().unwrap();
        let band = model.bands[3].key.clone();
        let revision = model.revision;
        dispatch_eq(
            &mut s,
            EqAction::Begin {
                band: band.clone(),
                revision,
                q_mode: false,
            },
        );
        dispatch_eq(
            &mut s,
            EqAction::Update {
                band: band.clone(),
                freq_hz: 1000.,
                vertical: -3.,
            },
        );
        let worker = Preview::start(&before.tracks()[0].devices()[0], 48_000, 3).unwrap();
        worker
            .request
            .send(s.eq_ui().drag.clone().unwrap())
            .unwrap();
        let curve = worker
            .result
            .recv_timeout(std::time::Duration::from_secs(5))?
            .unwrap();
        assert!((curve.iter().find(|p| p.0 == 1000.).unwrap().1 - 3.).abs() < 0.01);
        dispatch_eq(&mut s, EqAction::Cancel { band: band.clone() });
        assert!(s.eq_panel.gesture.is_none());
        dispatch_eq(
            &mut s,
            EqAction::BeginEntry {
                band,
                seed: "21000".into(),
            },
        );
        dispatch_eq(&mut s, EqAction::CommitEntry);
        assert!(s.eq_ui().entry_error.is_some());
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        Ok(())
    }

    #[test]
    fn low_rate_limits_frequency_without_losing_high_gain_bands() {
        let stamp = Stamp {
            session: ProjectId::new(),
            track: Some(TrackId::new()),
            device: None,
            revision: 1,
            rate: 16_000,
        };
        let slot = DeviceSlot::new(
            rizz_core::DeviceId::new(),
            DeviceKind::Builtin(BuiltinKind::Equalizer),
        )
        .with_params(rizz_core::ParamValues::new().with("band8_gain_db", 16.));
        let model = std::thread::spawn(move || build(stamp, &slot))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(model.bands.len(), 8);
        let shelf = &model.bands[7];
        assert!(shelf.gain_capable);
        assert_eq!(shelf.freq_bounds(&model), (20., 8000.));
        assert_eq!(shelf.freq_hz, 8000.);
        assert_eq!(shelf.gain_db, 16.);
        assert_eq!((shelf.min_gain_db, shelf.max_gain_db), (-18., 18.));
        assert_eq!((shelf.min_q, shelf.max_q), (0.1, 18.));
    }

    #[test]
    fn pass_drag_changes_frequency_only_and_rejects_forged_gain() -> anyhow::Result<()> {
        let mut s = fixture()?;
        let track = s.song.doc().tracks()[0].id();
        let device = s.song.doc().tracks()[0].devices()[0].id();
        for (key, value) in [("band6_gain_db", 15.), ("band6_mode", 4.)] {
            s.song
                .ctl
                .set_builtin_param(DeviceTarget::Track(track), device, key, value)?;
        }
        prepare_capture(&mut s);
        let before = s.song.doc().clone();
        let model = s.eq_panel.model.as_ref().unwrap();
        let revision = model.revision;
        let b = &model.bands[5];
        let band = b.key.clone();
        assert!(!b.gain_capable);
        assert_eq!(b.gain_db, 0.);
        let limit = 20_000_f32.min(model.sample_rate / 2.);
        assert_eq!(b.freq_bounds(model), (20., limit));
        assert!(
            s.song
                .ctl
                .set_eq_band(track, device, revision, 5, [Some(800.), Some(2.), None])
                .is_err()
        );
        dispatch_eq(
            &mut s,
            EqAction::Set {
                band: band.clone(),
                param: EqParam::Gain,
                value: 4.,
                revision,
            },
        );
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        dispatch_eq(
            &mut s,
            EqAction::Begin {
                band: band.clone(),
                revision,
                q_mode: false,
            },
        );
        dispatch_eq(
            &mut s,
            EqAction::Update {
                band: band.clone(),
                freq_hz: 50_000.,
                vertical: -3.,
            },
        );
        dispatch_eq(&mut s, EqAction::End { band });
        let edited = s.song.doc().tracks()[0].devices()[0].params();
        assert_eq!(edited.get("band6_freq_hz"), Some(limit));
        assert_eq!(edited.get("band6_gain_db"), Some(15.));
        assert!(s.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        Ok(())
    }

    #[test]
    fn latest_selection_and_one_undo_for_both_axes() -> anyhow::Result<()> {
        let mut s = fixture()?;
        assert!(update(&mut s, false));
        assert!(s.eq_panel.job.is_some());
        s.track = 1;
        prepare_capture(&mut s);
        let before = s.song.doc().clone();
        let track = before.tracks()[1].id();
        let slot = &before.tracks()[1].devices()[0];
        let model = s.eq_panel.model.as_ref().unwrap();
        assert!(model.key.contains(&slot.id().to_string()));
        assert!(model.response.len() >= 385);
        let band = model.bands[4].key.clone();
        let revision = model.revision;
        let history = s.song.ctl.undo_stack().undo_len();
        assert!(
            s.song
                .ctl
                .set_eq_band(track, slot.id(), revision, 4, [Some(800.), Some(99.), None])
                .is_err()
        );
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        for cancel in [true, false] {
            dispatch_eq(
                &mut s,
                EqAction::Begin {
                    band: band.clone(),
                    revision,
                    q_mode: false,
                },
            );
            dispatch_eq(
                &mut s,
                EqAction::Update {
                    band: band.clone(),
                    freq_hz: 800.,
                    vertical: 4.,
                },
            );
            assert!(Arc::ptr_eq(&before, s.song.doc()));
            let action = if cancel {
                EqAction::Cancel { band: band.clone() }
            } else {
                EqAction::End { band: band.clone() }
            };
            dispatch_eq(&mut s, action);
        }
        let edited = s.song.doc().tracks()[1].devices()[0].params();
        assert_eq!(edited.get("band5_freq_hz"), Some(800.));
        assert_eq!(edited.get("band5_gain_db"), Some(4.));
        assert_eq!(s.song.ctl.undo_stack().undo_len(), history + 1);
        assert!(s.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        assert!(
            s.song
                .ctl
                .set_eq_band(track, slot.id(), revision, 4, [Some(900.), None, None])
                .is_err()
        );
        Ok(())
    }
}
