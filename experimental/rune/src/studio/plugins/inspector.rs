//! Single UI-thread snapshot boundary for the native inspector and library.
//! No plugin calls during row layout. Never use a visible row or insert index
//! as a write address: both can change while the pointer is down.
use super::Studio;
use rizz_core::{DeviceId, DeviceKind, PluginInstanceId, ProjectId, edit::DeviceTarget};
use rizz_engine::automation::{Lanes, Parameter, Point, Shape};
use rizz_plugin_clap::param_ui::GenericParam;
use rizzdaw_rune::controller::plugins::{ParamGuard, ParamQueued, ParamReports, ParamStamp};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[path = "discovery.rs"]
mod discovery;

#[cfg(feature = "workspace-experimental")]
#[path = "paging.rs"]
mod paging;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    session: ProjectId,
    stamp: ParamStamp,
    owner: DeviceTarget,
    device: DeviceId,
    instance: PluginInstanceId,
    enabled: bool,
    frozen: bool,
    library: bool,
}

fn selected(s: &Studio) -> Option<Target> {
    if s.welcome.is_some() || s.prompt.is_some() || s.project_path.active() {
        return None;
    }
    if s.page != crate::Page::Plugins {
        let (owner, slot, locked) = crate::fx::external_selection(s)?;
        let DeviceKind::Clap { instance, .. } = slot.kind() else {
            return None;
        };
        return Some(Target {
            stamp: s.song.ctl.plugin_param_stamp(*instance)?,
            session: s.session_id,
            owner,
            device: slot.id(),
            instance: *instance,
            enabled: slot.enabled() && !locked,
            frozen: locked,
            library: false,
        });
    }
    let doc = s.song.doc();
    let (owner, slots) = match doc.tracks().get(s.track).filter(|_| !s.plugins.master) {
        Some(t) => (DeviceTarget::Track(t.id()), t.devices()),
        None => (DeviceTarget::Master, doc.master().devices()),
    };
    // Same clamped external-insert order as the library, including the
    // usize::MAX sentinel used immediately after an insert.
    let mut selected = None;
    for (i, slot) in slots
        .iter()
        .filter(|d| matches!(d.kind(), DeviceKind::Clap { .. }))
        .enumerate()
    {
        selected = Some(slot);
        if i == s.plugins.index {
            break;
        }
    }
    let slot = selected?;
    let DeviceKind::Clap { instance, .. } = slot.kind() else {
        return None;
    };
    Some(Target {
        stamp: s.song.ctl.plugin_param_stamp(*instance)?,
        session: s.session_id,
        owner,
        device: slot.id(),
        instance: *instance,
        enabled: slot.enabled(),
        frozen: false,
        library: true,
    })
}

#[derive(Default)]
pub(super) struct Inspector {
    target: Option<Target>,
    generation: u64,
    next: Option<Instant>,
    rows: Vec<GenericParam>,
    discovery: discovery::Discovery,
    // Only numeric changes invalidate a press. Meter churn elsewhere and
    // text-only changes must not cancel edits on a stable parameter.
    readbacks: HashMap<u32, u64>,
    reports: ParamReports,
    track_locked: bool,
    automation: Vec<u32>,
    bank: Option<Lanes>,
    error: Option<String>,
}

impl Inspector {
    pub(super) fn retire(&mut self) {
        self.target = None;
        self.generation = self.generation.wrapping_add(1);
        self.next = None;
        self.rows.clear();
        self.discovery.visible.clear();
        self.readbacks.clear();
        self.reports = ParamReports::default();
        self.track_locked = false;
        self.automation.clear();
        self.bank = None;
        self.error = None;
    }

    fn refresh(
        &mut self,
        target: Option<Target>,
        now: Instant,
        read: impl FnOnce(PluginInstanceId) -> anyhow::Result<Vec<GenericParam>>,
    ) -> bool {
        let switched = target != self.target;
        if switched {
            self.retire();
            self.target = target;
        }
        let Some(target) = target else {
            return switched;
        };
        if self.next.is_some_and(|next| next > now) {
            return false;
        }
        // The idle host wakes every 60 ms. Don't skip a full wake and
        // turn the 100 ms editor budget into a 120 ms refresh interval.
        self.next = Some(now + Duration::from_millis(50));
        let (rows, error) = match read(target.instance) {
            Ok(mut rows) => {
                // A hidden duplicate can be just as ambiguous to the host as
                // two visible parameters. Never offer edits for such a bank.
                let mut ids = std::collections::HashSet::with_capacity(rows.len());
                let duplicate = rows.iter().find(|row| !ids.insert(row.info.id));
                if let Some(row) = duplicate {
                    (
                        Vec::new(),
                        Some(format!(
                            "Duplicate plug-in parameter ID {} · editing disabled",
                            row.info.id
                        )),
                    )
                } else {
                    rows.retain(|p| !p.info.is_hidden);
                    (rows, None)
                }
            }
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        if !switched && self.rows == rows && self.error == error {
            return false;
        }
        let structural = !self
            .rows
            .iter()
            .map(|p| &p.info)
            .eq(rows.iter().map(|p| &p.info));
        if switched || structural {
            self.discovery.index(target, &rows);
        }
        if !switched && structural {
            self.generation = self.generation.wrapping_add(1);
            self.readbacks.clear();
        } else {
            // Same ordered descriptors. Remember observed A → B → A changes
            // even if no frame was painted while the value was B.
            for (old, new) in self.rows.iter().zip(&rows) {
                if old.value != new.value || old.normalized != new.normalized {
                    let epoch = self.readbacks.entry(new.info.id).or_default();
                    *epoch = epoch.wrapping_add(1);
                }
            }
        }
        self.rows = rows;
        self.error = error;
        true
    }
}

// Match the controller's device + class + ParamID binding. A foreign lane
// must not appear as either a removable point or a vacant Write target.
fn point_bank(track: &rizz_core::Track, target: Target) -> Option<Lanes> {
    let slot = track.devices().iter().find(|d| d.id() == target.device)?;
    let DeviceKind::Clap {
        instance,
        plugin_id,
        ..
    } = slot.kind()
    else {
        return None;
    };
    if *instance != target.instance || target.owner != DeviceTarget::Track(track.id()) {
        return None;
    }
    let mut bank = Lanes::read(track).ok()?;
    bank.lanes.retain(|lane| lane.device == target.device);
    let mut seen = std::collections::HashSet::new();
    for lane in &bank.lanes {
        match &lane.parameter {
            Parameter::Plugin {
                plugin_id: class,
                id,
            } if class == plugin_id && seen.insert(*id) => {}
            _ => return None,
        }
    }
    Some(bank)
}

pub(super) fn poll(s: &mut Studio) -> bool {
    let target = selected(s);
    let same_instance = target.map(|t| (t.session, t.instance))
        == s.plugins.inspector.target.map(|t| (t.session, t.instance));
    if !same_instance {
        s.plugins.param = 0;
    }
    let ctl = &s.song.ctl;
    let inspector = &mut s.plugins.inspector;
    let old_generation = inspector.generation;
    let anchor = inspector
        .discovery
        .visible
        .get(s.plugins.param)
        .filter(|_| same_instance)
        .map(|&index| inspector.rows[index].info.id);
    let mut eligible = None;
    let reports = target.and_then(|t| ctl.plugin_param_reports(t.instance));
    let reported = reports.is_some_and(|bank| !bank.same_bank(&inspector.reports));
    if reported {
        // A burst of native edits can end at the displayed value before the
        // next inspector read. Refresh the row guards even if the rows match.
        inspector.next = None;
    }
    let changed = inspector.refresh(target, Instant::now(), |instance| {
        let rows = ctl.effect_params(instance)?;
        if let Some(Target {
            owner: DeviceTarget::Track(track),
            enabled: true,
            library: false,
            ..
        }) = target
        {
            let locked = ctl.track_locked(track)?;
            let ids = if locked {
                Vec::new()
            } else {
                ctl.plugin_automation_ids(instance, &rows)
            };
            eligible = Some((locked, ids));
        }
        Ok(rows)
    });
    if let Some(bank) = reports {
        inspector.reports = bank.clone();
    }
    if old_generation != inspector.generation {
        #[cfg(feature = "workspace-experimental")]
        {
            s.plugins.param = paging::navigate(inspector.projected(), anchor, 0);
        }
        #[cfg(not(feature = "workspace-experimental"))]
        {
            s.plugins.param = inspector
                .projected()
                .position(|row| Some(row.info.id) == anchor)
                .unwrap_or(0);
        }
    }
    if let Some((locked, ids)) = eligible
        && (changed || locked != inspector.track_locked || ids != inspector.automation)
    {
        inspector.track_locked = locked;
        if let Some(address) = target
            && let DeviceTarget::Track(track) = address.owner
        {
            inspector.bank = s
                .song
                .doc()
                .track(track)
                .and_then(|t| point_bank(t, address));
        }
        inspector.automation = ids;
        return true;
    }
    changed || reported
}

pub(super) struct Snapshot<'a> {
    pub rows: &'a [GenericParam],
    pub visible: &'a [usize],
    readbacks: &'a HashMap<u32, u64>,
    reports: &'a ParamReports,
    pub generation: u64,
    pub target: Target,
}

pub(super) enum PointMode {
    Hidden,
    Blocked(&'static str, &'static str),
    Ready,
}

pub(super) fn snapshot(s: &Studio) -> Result<Snapshot<'_>, &str> {
    let state = &s.plugins.inspector;
    let target = selected(s)
        .filter(|t| Some(*t) == state.target)
        .ok_or("Reading plugin parameters…")?;
    if let Some(message) = &state.error {
        return Err(message);
    }
    Ok(Snapshot {
        rows: &state.rows,
        visible: &state.discovery.visible,
        readbacks: &state.readbacks,
        reports: &state.reports,
        generation: state.generation,
        target,
    })
}

/// Begin captures the original value and scope. Local previews don't touch
/// the host. Dropping the gesture cancels it without compensating writes.
#[derive(Clone)]
pub(super) struct Gesture {
    target: Target,
    generation: u64,
    readback: u64,
    guard: ParamGuard,
    before: GenericParam,
}

impl Snapshot<'_> {
    /// Short status for the paging header and a full explanation for help.
    /// Only track inserts in Devices have a point editor.
    pub fn point_mode(&self, s: &Studio) -> PointMode {
        let state = &s.plugins.inspector;
        if self.target.library || !matches!(self.target.owner, DeviceTarget::Track(_)) {
            return PointMode::Hidden;
        }
        let (status, help) = if self.target.frozen {
            (
                "Points · frozen",
                "Unfreeze the track to edit automation points",
            )
        } else if !self.target.enabled {
            (
                "Points · bypassed",
                "Enable the bypassed effect to edit automation points",
            )
        } else if state.track_locked {
            (
                "Points · locked",
                "Unlock the track to edit automation points",
            )
        } else if s.playing {
            (
                "Stop to edit points",
                "Stop playback to edit automation points at the playhead",
            )
        } else if state.bank.is_none() || state.automation.is_empty() {
            (
                "Points unavailable",
                "No editable automation lanes for this insert",
            )
        } else {
            return PointMode::Ready;
        };
        PointMode::Blocked(status, help)
    }

    pub fn page(&self, first: usize, delta: i32) -> impl Fn(&mut Studio) + use<> {
        let generation = self.generation;
        let target = self.target;
        move |s| {
            let inspector = &s.plugins.inspector;
            if selected(s) != Some(target)
                || inspector.target != Some(target)
                || inspector.generation != generation
                || s.plugins.param != first
            {
                return;
            }
            #[cfg(feature = "workspace-experimental")]
            {
                let anchor = inspector.projected().nth(first).map(|p| p.info.id);
                s.plugins.param = paging::navigate(inspector.projected(), anchor, delta);
            }
            #[cfg(not(feature = "workspace-experimental"))]
            {
                s.plugins.param = first
                    .saturating_add_signed(delta as isize)
                    .min(inspector.discovery.visible.len().saturating_sub(1));
            }
        }
    }

    pub fn point_controls(
        &self,
        s: &Studio,
        row: &GenericParam,
        name: &str,
        p: &super::Palette,
        u: f32,
    ) -> Option<rune::El> {
        let inspector = &s.plugins.inspector;
        if !inspector.automation.contains(&row.info.id) {
            return None;
        }
        let bank = inspector.bank.as_ref()?;
        let tick = s.position.max(0);
        let point = bank
            .lanes
            .iter()
            .find(|lane| {
                lane.device == self.target.device
                    && matches!(lane.parameter, Parameter::Plugin {id,..} if id == row.info.id)
            })
            .and_then(|lane| {
                lane.points
                    .binary_search_by_key(&tick, |point| point.tick)
                    .ok()
                    .map(|index| lane.points[index])
            });
        let value = row.value?;
        let next = Point {
            tick,
            value,
            shape: point.map_or(Shape::Linear, |p| p.shape),
        };
        let write = self.begin(row);
        let remove = write.clone();
        let key = format!(
            "param-lane-{}-{}-{tick}",
            write.key(),
            self.target.stamp.revision
        );
        let ready = !s.playing && !s.song.ctl.plugin_changes_pending();
        let label = if point.is_some() { "Replace" } else { "Write" };
        let action = format!("{label} {name} automation at tick {tick}");
        let hint = if s.playing {
            format!("{action} · Stop playback to edit a point")
        } else if !ready {
            format!("{action} · Waiting for the last plugin edit to commit")
        } else {
            format!("{action} with the current setting")
        };
        let mut controls = rune::el().key(key.clone()).size(110. * u, 29. * u).child(
            p.control(
                &format!("{key}-write"),
                label,
                70.,
                point.is_some(),
                move |s| write.point(s, tick, point, Some(next)),
            )
            .press_on_return()
            .disabled(!ready || point == Some(next))
            .label(hint.clone())
            .help(hint)
            .absolute(0., 0.),
        );
        if let Some(old) = point {
            controls = controls.child(
                p.control(&format!("{key}-remove"), "×", 30., false, move |s| {
                    remove.point(s, tick, Some(old), None)
                })
                .press_on_return()
                .disabled(!ready)
                .label(format!("Remove {name} point at tick {tick}"))
                .help(format!(
                    "Remove {name} point · {tick} ticks · value {}",
                    old.value
                ))
                .absolute(75. * u, 0.),
            );
        }
        Some(controls)
    }

    pub fn begin(&self, row: &GenericParam) -> Gesture {
        Gesture {
            target: self.target,
            generation: self.generation,
            guard: self.reports.guard(self.target.stamp, row.info.id),
            readback: self
                .readbacks
                .get(&row.info.id)
                .copied()
                .unwrap_or_default(),
            before: row.clone(),
        }
    }
}

impl Gesture {
    // Host text can change with tempo or units. Compare both numeric values
    // at full precision: a normalized position can hide a plain-value change.
    fn current(&self, inspector: &Inspector) -> bool {
        self.target.enabled
            && inspector.target == Some(self.target)
            && inspector.generation == self.generation
            && inspector
                .reports
                .guard(self.target.stamp, self.before.info.id)
                == self.guard
            && inspector
                .readbacks
                .get(&self.before.info.id)
                .copied()
                .unwrap_or_default()
                == self.readback
            && inspector.rows.iter().any(|row| {
                row.info == self.before.info
                    && row.value == self.before.value
                    && row.normalized == self.before.normalized
            })
    }

    fn point(&self, s: &mut Studio, tick: i64, old: Option<Point>, new: Option<Point>) {
        #[cfg(test)]
        POINT_ENTRIES.set(POINT_ENTRIES.get() + 1);
        let DeviceTarget::Track(track) = self.target.owner else {
            return;
        };
        let inspector = &s.plugins.inspector;
        if selected(s) != Some(self.target)
            || !self.current(inspector)
            || s.playing
            || s.song.ctl.plugin_changes_pending()
            || inspector.track_locked
            || s.position.max(0) != tick
            || !inspector.automation.contains(&self.before.info.id)
            || inspector.bank.is_none()
        {
            return;
        }
        let doc = s.song.doc().clone();
        #[cfg(test)]
        POINT_WRITES.set(POINT_WRITES.get() + 1);
        s.run(|ctl| {
            ctl.edit_plugin_automation(
                &doc,
                self.target.stamp.revision,
                (track, self.target.device, self.target.instance),
                &self.before,
                old,
                new,
            )
        });
    }

    pub fn focus_key(&self) -> String {
        format!(
            "param-value-{}-{}-{}-{}-{}",
            self.target.session,
            self.target.device,
            self.target.instance,
            self.target.stamp.activation,
            self.before.info.id,
        )
    }

    // Keep pointer presses bound to the original readback even if the node
    // under the pointer is rebuilt between press and release.
    pub fn key(&self) -> String {
        format!(
            "{}-{}-{}-{}-{}-{}",
            self.focus_key(),
            self.generation,
            self.readback,
            self.guard.reported,
            self.before.value.map_or(0, f64::to_bits),
            self.before.normalized.map_or(0, f64::to_bits)
        )
    }

    pub fn commit(&self, s: &mut Studio, normalized: f64) -> Option<ParamQueued> {
        if self.before.normalized == Some(normalized)
            || selected(s) != Some(self.target)
            || !self.current(&s.plugins.inspector)
        {
            return None;
        }
        let mut queued = None;
        s.run(|ctl| {
            queued = ctl.commit_effect_param(
                self.target.owner,
                self.target.device,
                self.target.instance,
                self.guard,
                &self.before,
                normalized,
            )?;
            Ok(())
        });
        s.plugins.inspector.next = None;
        queued
    }
}

#[cfg(test)]
#[path = "bridge_qualification.rs"]
mod bridge_qualification;

#[cfg(test)]
thread_local! {
    static POINT_ENTRIES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static POINT_WRITES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn target() -> Target {
        Target {
            session: ProjectId::new(),
            stamp: ParamStamp {
                revision: 1,
                activation: 1,
                serial: 0,
            },
            owner: DeviceTarget::Master,
            device: DeviceId::new(),
            instance: PluginInstanceId::new(),
            enabled: true,
            frozen: false,
            library: true,
        }
    }

    #[test]
    fn point_bank_requires_same_class_and_instance_on_the_owner() {
        use rizz_core::{DeviceSlot, Rgb, Track, TrackId};
        use rizz_engine::automation::Lane;

        let owner = TrackId::new();
        let address = Target {
            owner: DeviceTarget::Track(owner),
            library: false,
            ..target()
        };
        let slot = DeviceSlot::new(
            address.device,
            DeviceKind::Clap {
                instance: address.instance,
                plugin_id: "org.example.gain".into(),
                plugin_name: "Gain".into(),
                state: None,
            },
        );
        let track = Track::new(owner, "Channel", Rgb::new(1, 2, 3)).with_devices(vec![slot.into()]);
        let point = Point {
            tick: 120,
            value: 1.23456789,
            shape: Shape::Step,
        };
        let saved = |class: &str| {
            let mut bank = Lanes::default();
            bank.lanes.push(Lane {
                device: address.device,
                parameter: Parameter::Plugin {
                    plugin_id: class.into(),
                    id: 42,
                },
                points: vec![point],
            });
            track.clone().with_passthrough(bank.apply(&track).unwrap())
        };
        let right = saved("org.example.gain");
        assert_eq!(
            point_bank(&right, address).unwrap().lanes[0].points,
            [point]
        );
        assert!(point_bank(&saved("org.example.other"), address).is_none());
        let other = Target {
            instance: PluginInstanceId::new(),
            ..address
        };
        assert!(point_bank(&right, other).is_none());
    }

    pub(super) fn gain(id: u32) -> GenericParam {
        GenericParam {
            info: rizz_core::plugin_api::PluginParamInfo {
                id,
                name: "Gain".into(),
                module: String::new(),
                min: -1.,
                max: 1.,
                default: 0.,
                is_stepped: false,
                is_hidden: false,
                is_read_only: false,
            },
            value: Some(0.),
            normalized: Some(0.5),
            value_text: Some("0.000".into()),
        }
    }

    #[test]
    fn mounted_point_actions_fit_beside_or_below_the_value_and_explain_blocks() -> anyhow::Result<()>
    {
        use rune::{Env, Runtime};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        // Mount the production row renderer with a synthetic polled bank. No
        // live instance: selection and write permission are never fabricated.
        let mount = |size| -> anyhow::Result<Runtime<Studio>> {
            let mut s = Studio::new(crate::score::Score::load(&path, true)?);
            s.position = 120;
            s.playing = false;
            let address = Target {
                owner: DeviceTarget::Track(s.song.doc().tracks()[0].id()),
                library: false,
                ..target()
            };
            let state = &mut s.plugins.inspector;
            state.refresh(Some(address), Instant::now(), |_| {
                let mut first = gain(42);
                first.info.module = "Output".into();
                let mut second = gain(43);
                second.info.module = "Output".into();
                Ok(vec![first, second])
            });
            state.automation = vec![42, 43];
            state.bank = Some(Lanes::default());
            let mut rt = Runtime::new(
                s,
                |s: &Studio, cx: &mut rune::Cx<Studio>| {
                    let (w, h) = cx.window_size();
                    let p = super::super::Palette::new(s.style, w, h, 1.);
                    let state = &s.plugins.inspector;
                    let target = state.target.unwrap();
                    let snapshot = Snapshot {
                        rows: &state.rows,
                        visible: &state.discovery.visible,
                        readbacks: &state.readbacks,
                        reports: &state.reports,
                        target,
                        generation: state.generation,
                    };
                    super::super::parameter_rows(
                        s,
                        &p,
                        w,
                        h,
                        "Effect",
                        target.enabled,
                        Ok(snapshot),
                    )
                },
                size,
                Env::new(true, 1.),
            );
            rt.frame(0.016);
            Ok(rt)
        };
        for (w, h, stacked) in [
            (310., 104., true),
            (444., 104., true),
            (445., 104., false),
            (310., 73., false),
        ] {
            let rt = mount((w, h))?;
            let nodes = rt.elements();
            let by_suffix = |suffix: &str| {
                nodes
                    .iter()
                    .find(|n| n.key.as_deref().is_some_and(|key| key.ends_with(suffix)))
                    .unwrap()
            };
            let write = by_suffix("-write");
            assert!(write.focusable && !write.disabled);
            assert!(
                write
                    .label
                    .as_deref()
                    .is_some_and(|l| l.starts_with("Write Gain · Output · #42 "))
            );
            assert!(by_suffix("param-prev").disabled);
            assert!(!by_suffix("param-next").disabled);
            let [find_x, _, find_w, _] = by_suffix("-find").rect;
            let [clear_x, _, clear_w, _] = by_suffix("-find-clear").rect;
            assert!(find_w >= 80. && find_x + find_w <= clear_x);
            assert!(clear_x + clear_w <= by_suffix("param-prev").rect[0]);
            assert_eq!(
                nodes
                    .iter()
                    .filter(|n| n.key.as_deref().is_some_and(|k| k.ends_with("-pin")))
                    .count(),
                1
            );
            let [x, y, width, height] = write.rect;
            let [plus_x, plus_y, plus_w, plus_h] = by_suffix("-1").rect;
            assert!(x >= 0. && y >= 0. && x + width <= w && y + height <= h);
            if stacked {
                assert!(plus_y + plus_h <= y);
            } else {
                assert!(plus_x + plus_w <= x);
            }
        }
        let mut rt = mount((310., 104.))?;
        rt.update(|s, _| {
            let state = &mut s.plugins.inspector;
            state
                .bank
                .as_mut()
                .unwrap()
                .lanes
                .push(rizz_engine::automation::Lane {
                    device: state.target.unwrap().device,
                    parameter: Parameter::Plugin {
                        plugin_id: "org.example.gain".into(),
                        id: 42,
                    },
                    points: vec![Point {
                        tick: 120,
                        value: 0.7,
                        shape: Shape::Step,
                    }],
                });
        });
        rt.frame(0.016);
        for action in [
            "Replace Gain · Output · #42 ",
            "Remove Gain · Output · #42 ",
        ] {
            assert!(rt.elements().iter().any(|n| n.focusable
                && !n.disabled
                && n.label.as_deref().is_some_and(|l| l.starts_with(action))));
        }
        rt.update(|s, _| s.plugins.param = 1);
        rt.frame(0.016);
        assert!(rt.elements().iter().any(|n| {
            n.label
                .as_deref()
                .is_some_and(|l| l.starts_with("Write Gain · Output · #43 "))
        }));
        for reason in ["Stop playback", "Unlock", "Enable", "Unfreeze"] {
            let mut rt = mount((310., 104.))?;
            rt.update(|s, _| s.plugins.param = 1);
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
            let write = rt
                .elements()
                .into_iter()
                .find(|n| n.key.as_deref().is_some_and(|k| k.ends_with("-write")))
                .unwrap()
                .key
                .clone()
                .unwrap();
            let before = rt.state.song.doc().clone();
            POINT_ENTRIES.set(0);
            POINT_WRITES.set(0);
            assert!(rt.accessibility_action(&write, rune::accesskit::Action::Click, None));
            rt.frame(0.016);
            assert_eq!(POINT_ENTRIES.get(), 1);
            rt.update(|_, tx| tx.focus(write.clone(), true));
            rt.frame(0.016);
            let key = rune::KeyEvent::from(rune::Key::Enter);
            rt.key(key.clone());
            rt.key_up(key.clone());
            rt.frame(0.016);
            assert_eq!(POINT_ENTRIES.get(), 2);
            let (x, y) = rt.find(&write).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            assert_eq!(POINT_ENTRIES.get(), 3);
            rt.update(|_, tx| tx.focus(write.clone(), true));
            rt.frame(0.016);
            POINT_ENTRIES.set(0);
            rt.update(|s, _| {
                s.playing = reason == "Stop playback";
                let state = &mut s.plugins.inspector;
                state.track_locked = reason == "Unlock";
                let target = state.target.as_mut().unwrap();
                target.frozen = reason == "Unfreeze";
                target.enabled = !target.frozen && reason != "Enable";
            });
            rt.frame(0.016);
            let nodes = rt.elements();
            assert!(
                nodes
                    .iter()
                    .any(|n| n.key.as_deref() == Some("param-point-status")
                        && n.label.as_deref().is_some_and(|l| l.starts_with(reason)))
            );
            let retained = nodes
                .iter()
                .filter(|n| {
                    n.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("param-lane-"))
                })
                .count();
            let accepted = rt.accessibility_action(&write, rune::accesskit::Action::Click, None);
            assert!(!accepted);
            rt.key(key.clone());
            rt.key_up(key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
            let settled = rt
                .elements()
                .iter()
                .filter(|n| {
                    n.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("param-lane-"))
                })
                .count();
            eprintln!(
                "{reason}: retained={retained} accepted={accepted} entries={} writes={} settled={settled}",
                POINT_ENTRIES.get(),
                POINT_WRITES.get()
            );
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(POINT_ENTRIES.get(), 0);
            assert_eq!(POINT_WRITES.get(), 0);
            assert_eq!(settled, 0);
        }
        Ok(())
    }

    #[test]
    fn focus_survives_readback_but_old_press_cannot_write_after_value_change() {
        let address = target();
        let mut inspector = Inspector::default();
        let now = Instant::now();
        let mut row = gain(42);
        inspector.refresh(Some(address), now, |_| Ok(vec![row.clone()]));
        let press = |state: &Inspector| bridge_qualification::begin(state, 42);
        let old = press(&inspector);
        row.value_text = Some("0".into());
        inspector.refresh(Some(address), now + Duration::from_secs(1), |_| {
            Ok(vec![row.clone()])
        });
        assert!(old.current(&inspector));
        // Adding this plain value to 1 rounds back to 1: same normalized
        // position and display text, but a distinct stored point value.
        row.value = Some(1e-20);
        inspector.refresh(Some(address), now + Duration::from_secs(2), |_| {
            Ok(vec![row])
        });
        let new = press(&inspector);
        assert_eq!(old.focus_key(), new.focus_key());
        assert_ne!(old.key(), new.key());
        assert!(!old.current(&inspector));
        assert!(new.current(&inspector));
        inspector.retire();
        assert!(!new.current(&inspector));
    }

    #[test]
    fn hidden_inspector_never_queries_and_reselection_retires_old_gestures() {
        let mut state = Inspector::default();
        let a = target();
        let b = Target {
            instance: PluginInstanceId::new(),
            ..a
        };
        let now = Instant::now();
        assert!(!state.refresh(None, now, |_| panic!("hidden")));
        assert!(state.refresh(Some(a), now, |id| {
            assert_eq!(id, a.instance);
            Ok(vec![])
        }));
        let first = state.generation;
        assert!(!state.refresh(Some(a), now, |_| panic!("read twice in one tick")));
        assert!(state.refresh(Some(b), now, |id| {
            assert_eq!(id, b.instance);
            anyhow::bail!("offline")
        }));
        assert_eq!(state.error.as_deref(), Some("offline"));
        assert!(state.refresh(Some(a), now, |_| Ok(vec![])));
        assert_ne!(state.generation, first);
        assert!(state.error.is_none());
        assert!(state.refresh(None, now, |_| panic!("unmounted")));
        assert!(state.target.is_none());
    }
}
