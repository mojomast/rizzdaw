//! Studio side of the inspector handoff. Resolve (device, instance, ParamID,
//! generation) against the current snapshot at Begin; retain its Gesture
//! rather than reconstructing one at release. Keep Sets local, drop on Cancel,
//! consume once on matching Commit. Keep point commands on their own path.
//! ParamQueued identifies the admitted send only. Still needed: an applied
//! receipt bound to that serial and rollback on capture failure.
//! A dirty instance is not an acknowledgement or an undo boundary.
use super::*;
use anyhow::{Context, Result, ensure};
use rizz_plugin::{CacheEntry, EntryStatus, FileKey, ScanCache};
use std::{path::PathBuf, sync::Arc};

pub(super) fn begin(state: &Inspector, id: u32) -> Gesture {
    let snap = Snapshot {
        rows: &state.rows,
        visible: &state.discovery.visible,
        readbacks: &state.readbacks,
        reports: &state.reports,
        generation: state.generation,
        target: state.target.unwrap(),
    };
    snap.begin(snap.rows.iter().find(|p| p.info.id == id).unwrap())
}

#[test]
fn identical_readback_cannot_revive_a_press_across_scope_changes() {
    let a = tests::target();
    let now = Instant::now();
    let mut state = Inspector::default();
    let read = |_| Ok(vec![tests::gain(42)]);
    assert!(state.refresh(Some(a), now, read));
    for other in [
        Target {
            stamp: ParamStamp {
                activation: a.stamp.activation + 1,
                ..a.stamp
            },
            ..a
        },
        Target {
            stamp: ParamStamp {
                serial: a.stamp.serial + 1,
                ..a.stamp
            },
            ..a
        },
        Target {
            session: ProjectId::new(),
            ..a
        },
        Target {
            stamp: ParamStamp {
                revision: a.stamp.revision + 1,
                ..a.stamp
            },
            ..a
        },
        Target {
            owner: DeviceTarget::Track(rizz_core::TrackId::new()),
            ..a
        },
        Target {
            device: DeviceId::new(),
            ..a
        },
        Target {
            instance: PluginInstanceId::new(),
            ..a
        },
        Target {
            enabled: false,
            ..a
        },
        Target {
            library: false,
            ..a
        },
    ] {
        let held = begin(&state, 42);
        assert!(held.current(&state));
        // Both switches must beat the read throttle, even within one frame.
        assert!(state.refresh(Some(other), now, read));
        assert!(!held.current(&state));
        if other.stamp.activation != a.stamp.activation {
            assert_ne!(held.focus_key(), begin(&state, 42).focus_key());
        }
        assert!(state.refresh(Some(a), now, read));
        let fresh = begin(&state, 42);
        assert_eq!(held.focus_key(), fresh.focus_key());
        assert_ne!(held.key(), fresh.key());
        assert!(!held.current(&state));
    }
}

#[test]
fn numeric_round_trip_retires_only_the_changed_parameter_press() {
    let mut state = Inspector::default();
    let address = tests::target();
    let mut now = Instant::now();
    let mut refresh = |state: &mut Inspector, row| {
        now += Duration::from_millis(60);
        assert!(state.refresh(Some(address), now, |_| Ok(vec![row, tests::gain(7)])));
    };
    let original = tests::gain(42);
    refresh(&mut state, original.clone());
    let sibling = begin(&state, 7);
    for changed in [
        GenericParam {
            value: Some(1e-20),
            ..original.clone()
        },
        GenericParam {
            normalized: Some(0.6),
            ..original.clone()
        },
        GenericParam {
            value: None,
            normalized: None,
            ..original.clone()
        },
    ] {
        let held = begin(&state, 42);
        refresh(&mut state, changed);
        refresh(&mut state, original.clone());
        let fresh = begin(&state, 42);
        assert_eq!(held.before, fresh.before);
        assert_eq!(held.generation, fresh.generation);
        assert_eq!(held.focus_key(), fresh.focus_key());
        assert_ne!(held.key(), fresh.key());
        assert!(!held.current(&state));
        assert!(fresh.current(&state));
        assert!(sibling.current(&state));
    }
}

#[test]
fn inspector_rechecks_editor_readback_on_the_next_idle_host_poll() {
    let mut state = Inspector::default();
    let address = tests::target();
    let now = Instant::now();
    let mut gain = tests::gain(42);
    assert!(state.refresh(Some(address), now, |_| Ok(vec![gain.clone()])));
    let press = begin(&state, 42);
    gain.value = Some(0.75);
    assert!(
        state.refresh(Some(address), now + Duration::from_millis(60), |_| Ok(
            vec![gain]
        ))
    );
    assert!(!press.current(&state));
}

#[test]
fn reorder_then_hidden_collision_retires_the_entire_bank_even_after_recovery() {
    let mut state = Inspector::default();
    let address = tests::target();
    let mut now = Instant::now();
    let mut refresh = |state: &mut Inspector, rows| {
        now += Duration::from_secs(1);
        assert!(state.refresh(Some(address), now, |_| Ok(rows)));
    };
    let a = tests::gain(17);
    let b = tests::gain(42);
    refresh(&mut state, vec![a.clone(), b.clone()]);
    let first = begin(&state, 42);
    refresh(&mut state, vec![b.clone(), a.clone()]);
    let second = begin(&state, 42);
    assert!(!first.current(&state));
    assert!(second.current(&state));
    assert_eq!(first.focus_key(), second.focus_key());
    let mut hidden = a.clone();
    hidden.info.is_hidden = true;
    refresh(&mut state, vec![b.clone(), a.clone(), hidden]);
    assert!(state.rows.is_empty());
    assert!(state.error.as_deref().unwrap().contains("17"));
    refresh(&mut state, vec![b, a]);
    assert!(state.error.is_none());
    assert!(!second.current(&state));
    assert!(begin(&state, 42).current(&state));
}

// Explicit opt-in only: scan_one executes the supplied native module. Use
// the repository's test-support/rizz-test-plugin, never an installed plugin.
// Two disposable instances, null audio, no editor and no project publication.
pub(super) fn pair() -> Result<(Studio, DeviceId, DeviceId)> {
    let path = PathBuf::from(std::env::var_os("RIZZ_TEST_PLUGIN").context("RIZZ_TEST_PLUGIN")?);
    let key = FileKey::from_file(&path)?;
    let plugins = rizz_plugin_clap::scan_one(&path)?;
    ensure!(key == FileKey::from_file(&path)?, "Fixture changed");
    let mut cache = ScanCache::new();
    cache.upsert(CacheEntry {
        key,
        status: EntryStatus::Ok { plugins },
    });
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(crate::score::Score::load(&source, true)?);
    s.song.ctl.adopt_scan(cache);
    let owner = DeviceTarget::Track(s.song.doc().tracks()[0].id());
    let a = s.song.ctl.add_effect(owner, "org.rizzdaw.test-plugin")?;
    let b = s.song.ctl.add_effect(owner, "org.rizzdaw.test-plugin")?;
    s.page = crate::Page::Devices;
    Ok((s, a, b))
}

pub(super) fn select_gain(s: &mut Studio, device: DeviceId) -> Gesture {
    s.fx.select(Some(device));
    poll(s);
    let snap = snapshot(s).unwrap();
    assert_eq!(snap.target.device, device);
    assert!(matches!(snap.point_mode(s), PointMode::Ready));
    let gain = snap.rows.iter().find(|row| row.info.id == 1).unwrap();
    assert_eq!(gain.value, Some(1.));
    assert_eq!(gain.normalized, Some(0.5));
    assert_eq!(gain.value_text.as_deref(), Some("1.000 x"));
    snap.begin(gain)
}

fn gains(s: &Studio, a: &Gesture, b: &Gesture) -> Result<[f64; 2]> {
    let gain = |g: &Gesture| {
        s.song
            .ctl
            .effect_params(g.target.instance)?
            .iter()
            .find(|p| p.info.id == 1)
            .and_then(|p| p.value)
            .context("Missing gain")
    };
    Ok([gain(a)?, gain(b)?])
}

#[test]
#[ignore = "requires RIZZ_TEST_PLUGIN pointing to the project-owned CLAP fixture"]
fn late_release_cancel_noop_and_failed_commit_preserve_redo() -> Result<()> {
    let (mut s, a, b) = pair()?;
    let held = select_gain(&mut s, a);
    let before = s.song.doc().clone();
    s.fx.select(Some(b));
    assert!(snapshot(&s).is_err());
    assert!(held.commit(&mut s, 0.125).is_none()); // selection changed before the next poll
    let sibling = select_gain(&mut s, b);
    assert_ne!(held.target.instance, sibling.target.instance);
    assert_eq!(held.before, sibling.before);
    // Even a perfectly matching descriptor/value cannot authorize a write
    // across instances if an adapter pairs the wrong device with the press.
    let err = s
        .song
        .ctl
        .commit_effect_param(
            held.target.owner,
            b,
            held.target.instance,
            held.guard,
            &held.before,
            0.125,
        )
        .unwrap_err();
    assert!(err.to_string().contains("Plugin instance changed"));
    let returned = select_gain(&mut s, a);
    assert_ne!(held.generation, returned.generation);
    assert!(held.commit(&mut s, 0.125).is_none()); // same selection again, wrong generation
    assert!(!s.song.ctl.plugin_changes_pending());

    s.song
        .ctl
        .change_effect(held.target.owner, a, Some(false))?;
    let bypassed = s.song.doc().clone();
    poll(&mut s);
    let snap = snapshot(&s).unwrap();
    assert!(matches!(snap.point_mode(&s), PointMode::Blocked(..)));
    let gain = snap.rows.iter().find(|row| row.info.id == 1).unwrap();
    assert!(snap.begin(gain).commit(&mut s, 0.125).is_none());
    assert!(!s.song.ctl.plugin_changes_pending());
    assert!(s.song.ctl.undo()?);
    let revision = s.song.ctl.document_revision();
    assert!(returned.commit(&mut s, 0.125).is_none()); // same document Arc, different revision
    drop(select_gain(&mut s, a)); // cancelling never sends a restore write
    let current = select_gain(&mut s, a);
    s.notice = "unchanged".into();
    assert!(current.commit(&mut s, 0.5).is_none());
    assert_eq!(s.notice, "unchanged");
    assert!(!s.song.ctl.plugin_changes_pending());
    assert!(current.commit(&mut s, f64::NAN).is_none());
    assert!(s.notice.contains("Invalid parameter position"));
    assert!(!s.song.ctl.plugin_changes_pending());
    assert_eq!(gains(&s, &held, &sibling)?, [1., 1.]);
    assert_eq!(s.song.ctl.document_revision(), revision);
    assert!(Arc::ptr_eq(&before, s.song.doc()));
    assert!(s.song.ctl.redo()?);
    assert!(Arc::ptr_eq(&bypassed, s.song.doc()));
    Ok(())
}

fn settle(s: &mut Studio) -> Result<()> {
    let start = Instant::now();
    loop {
        let status = s.song.ctl.poll_plugins();
        if !s.song.ctl.plugin_changes_pending() && s.song.ctl.offline_inserts() == 0 {
            return Ok(());
        }
        ensure!(
            start.elapsed().as_secs() < 4,
            "Plugin did not settle: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "requires RIZZ_TEST_PLUGIN pointing to the project-owned CLAP fixture"]
fn queued_commit_is_not_history_and_undo_restores_both_readbacks() -> Result<()> {
    let (mut s, a, b) = pair()?;
    let sibling = select_gain(&mut s, b);
    let press = select_gain(&mut s, a);
    let before = s.song.doc().clone();
    let revision = s.song.ctl.document_revision();
    s.song.ctl.play()?;
    let queued = press.commit(&mut s, 0.125).context("Gain was not queued")?;
    assert_eq!(queued.stamp, press.target.stamp);
    assert_eq!(queued.device, a);
    assert_eq!(queued.instance, press.target.instance);
    assert_eq!(queued.param, 1);
    assert_eq!(queued.requested_plain, 0.25);
    // Before even polling the inspector or advancing history, the retained
    // callback and a direct retry at the controller must both be inert.
    assert!(snapshot(&s).is_err());
    assert!(press.commit(&mut s, 0.75).is_none());
    let err = s
        .song
        .ctl
        .commit_effect_param(
            press.target.owner,
            a,
            queued.instance,
            press.guard,
            &press.before,
            0.75,
        )
        .unwrap_err();
    assert!(err.to_string().contains("gesture expired"));
    assert_eq!(
        s.song.ctl.plugin_param_stamp(sibling.target.instance),
        Some(sibling.target.stamp)
    );
    assert!(s.song.ctl.plugin_changes_pending(), "{}", s.notice);
    assert!(Arc::ptr_eq(&before, s.song.doc()));
    assert_eq!(s.song.ctl.document_revision(), revision);
    settle(&mut s)?;
    s.song.ctl.stop()?;
    assert_eq!(s.song.ctl.document_revision(), revision + 1);
    assert_eq!(gains(&s, &press, &sibling)?, [0.25, 1.]);
    let changed = s.song.doc().clone();
    assert!(snapshot(&s).is_err());
    poll(&mut s);
    let updated = snapshot(&s).unwrap();
    let gain = updated.rows.iter().find(|row| row.info.id == 1).unwrap();
    assert_eq!(gain.normalized, Some(0.125));
    assert_eq!(gain.value_text.as_deref(), Some("0.250 x"));
    assert_ne!(press.generation, updated.generation);
    assert_eq!(
        changed.tracks()[0].devices()[1],
        before.tracks()[0].devices()[1]
    );
    assert!(s.song.ctl.undo()?);
    settle(&mut s)?;
    assert!(Arc::ptr_eq(&before, s.song.doc()));
    assert_eq!(gains(&s, &press, &sibling)?, [1., 1.]);
    assert!(s.song.ctl.redo()?);
    settle(&mut s)?;
    assert!(Arc::ptr_eq(&changed, s.song.doc()));
    assert_eq!(gains(&s, &press, &sibling)?, [0.25, 1.]);
    assert!(s.song.ctl.undo()?);
    settle(&mut s)?;
    assert!(Arc::ptr_eq(&before, s.song.doc()));
    assert_eq!(gains(&s, &press, &sibling)?, [1., 1.]);
    Ok(())
}

#[test]
#[ignore = "requires RIZZ_TEST_PLUGIN pointing to the project-owned CLAP fixture"]
fn point_actions_reject_stale_tick_and_preserve_the_other_instance_lane() -> Result<()> {
    let (mut s, a, b) = pair()?;
    let original = s.song.doc().clone();
    let point = Point {
        tick: 960,
        value: 1.,
        shape: Shape::Linear,
    };
    let sibling = select_gain(&mut s, b);
    s.position = point.tick + 1;
    sibling.point(&mut s, point.tick, None, Some(point));
    assert!(Arc::ptr_eq(&original, s.song.doc()));
    s.position = point.tick;
    sibling.point(&mut s, point.tick, None, Some(point));
    let one = s.song.doc().clone();
    let press = select_gain(&mut s, a);
    assert!(s.plugins.inspector.bank.as_ref().unwrap().lanes.is_empty());
    assert_eq!(
        point_bank(&one.tracks()[0], sibling.target).unwrap().lanes[0].points,
        [point]
    );
    press.point(&mut s, point.tick, None, Some(point));
    let both = s.song.doc().clone();
    assert_eq!(Lanes::read(&both.tracks()[0]).unwrap().lanes.len(), 2);
    let remove = select_gain(&mut s, a);
    s.playing = true;
    remove.point(&mut s, point.tick, Some(point), None);
    assert!(Arc::ptr_eq(&both, s.song.doc()));
    s.playing = false;
    s.page = crate::Page::Plugins;
    s.plugins.index = 0;
    poll(&mut s);
    assert!(matches!(
        snapshot(&s).unwrap().point_mode(&s),
        PointMode::Hidden
    ));
    remove.point(&mut s, point.tick, Some(point), None);
    assert!(Arc::ptr_eq(&both, s.song.doc()));
    s.page = crate::Page::Devices;
    let fresh = select_gain(&mut s, a);
    remove.point(&mut s, point.tick, Some(point), None);
    assert!(Arc::ptr_eq(&both, s.song.doc()));
    fresh.point(&mut s, point.tick, Some(point), None);
    assert_eq!(s.song.doc().tracks(), one.tracks());
    assert!(!s.song.ctl.plugin_changes_pending());
    for expected in [both, one, original] {
        assert!(s.song.ctl.undo()?);
        assert!(Arc::ptr_eq(s.song.doc(), &expected));
    }
    Ok(())
}
