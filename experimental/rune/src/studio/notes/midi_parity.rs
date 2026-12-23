use super::*;
use rune::{Cx, Env, Runtime};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[test]
fn mounted_roll_targets_same_cell_repeats_and_their_visible_sustains() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Repeats.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    let track = s.song.doc().tracks()[0].id();
    let id = s.song.ctl.append_midi(track)?;
    // Two off-grid attacks inside the first 240 ticks, with the second
    // extending through two more columns. Leave a sliver at the right edge.
    for (start, duration) in [(30, 66), (140, 570), (3839, 1)] {
        let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
        s.song.ctl.insert_note(&clip, start, 64, duration, 90)?;
    }
    s.song.reindex();
    s.select_clip(0, 0);
    s.switch(Page::Notes);
    let mut rt = Runtime::new(
        s,
        |s, _: &mut Cx<Studio>| view(s, &Palette::new(s.style, 1600., 860., 1.), 1600., 620.),
        (1600., 620.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    // Drive real coordinates derived from the roll, never the hit elements.
    let [left, _, width, _] = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("notes-grid"))
        .unwrap()
        .rect;
    let (_, y) = rt.find(&format!("notes-cell-{id}-64-0")).unwrap();
    let x = |tick: i64| left + width * tick as f32 / 3840.;
    let primary =
        |rt: &Runtime<Studio>| selected_note_index(&rt.state, current(&rt.state).unwrap());
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    for (at, expected) in [
        (x(60), 0),
        (x(180), 1),
        (left + width - 0.5, 2),
        (x(600), 1),
    ] {
        rt.pointer_down(at, y);
        rt.frame(0.016);
        rt.pointer_up(at, y);
        rt.frame(0.016);
        assert_eq!(primary(&rt), Some(expected));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    // An interrupted press on a different attack in the same cell must not
    // inherit the prior release, even if the same note bars stay mounted.
    rt.pointer_down(x(60), y);
    rt.frame(0.016);
    assert_eq!(rt.state.notes.drag.as_ref().unwrap().index, 0);
    rt.update(|s, tx| {
        interrupt_pointer(s);
        tx.instant();
    });
    rt.frame(0.016);
    rt.pointer_up(x(60), y);
    rt.frame(0.016);
    assert_eq!(primary(&rt), Some(1));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    // A drag on the sustain moves the whole second note by one step, not
    // a fresh note at tick 480. The first onset remains independently erasable.
    rt.pointer_down(x(600), y);
    rt.frame(0.016);
    rt.pointer_move(x(840), y);
    rt.frame(0.016);
    rt.pointer_up(x(840), y);
    rt.frame(0.016);
    let notes = |rt: &Runtime<Studio>| {
        Controller::midi_grid(current(&rt.state).unwrap())
            .unwrap()
            .notes
            .into_iter()
            .map(|n| (n.start, n.duration))
            .collect::<Vec<_>>()
    };
    assert_eq!(notes(&rt), [(30, 66), (380, 570), (3839, 1)]);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    rt.update(|s, tx| {
        s.song.reindex();
        tx.instant();
    });
    rt.frame(0.016);
    rt.secondary_down(x(60), y);
    rt.secondary_up(x(60), y);
    rt.frame(0.016);
    assert_eq!(notes(&rt), [(140, 570), (3839, 1)]);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn imported_last_bar_uses_source_time_even_with_one_bar_append_default() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Late.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    let midi = dir.path().join("Late.mid");
    // 480 PPQ. A single attack 121 pulses into bar 32, well past the
    // previous import ceiling. The first 31 bars are intentional silence.
    fs::write(&midi, b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x0e\x83\xd1\x79\x90\x40\x5a\x78\x80\x40\0\0\xff\x2f\0")?;
    let track = s.song.doc().tracks()[0].id();
    let id = s.song.ctl.import_midi(track, &midi)?;
    s.song.reindex();
    s.select_clip(0, 0);
    s.switch(Page::Notes);
    let mut rt = Runtime::new(
        s,
        |s, _: &mut Cx<Studio>| view(s, &Palette::new(s.style, 1600., 860., 1.), 1600., 620.),
        (1600., 620.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    let text = |key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap()
            .text
            .unwrap()
    };
    assert_eq!(text("notes-new-length"), "New bars");
    assert_eq!(text("notes-bar-range"), "29–32/32");
    assert_eq!(text("notes-ruler-119040"), "32.1");
    assert!(rt.find("notes-timing").is_some());
    rt.click(&format!("notes-cell-{id}-64-119280"));
    rt.frame(0.016);
    let clip = current(&rt.state).unwrap();
    assert_eq!(selected_note_index(&rt.state, clip), Some(0));
    let note = Controller::midi_grid(clip)?.notes[0];
    assert_eq!(
        (note.start, note.duration, note.velocity),
        (119_282, 240, 90)
    );
    Ok(())
}

// CLI new-song's Lead is a 512-attack arpeggio at 64 bars. Use the CLI
// notes replacement operation's exact row format; keep the final swung hit.
fn starter_lead() -> Value {
    rizz_engine::compose::generate(&json!({
        "bars":64, "style":"arp", "tone":"Prism", "scale":"minor", "swing":31
    }))
    .unwrap()
}

fn lead() -> Value {
    let mut midi = starter_lead();
    let notes = midi["notes"].as_array_mut().unwrap();
    assert_eq!(notes.len(), 512);
    notes.drain(8..124);
    assert_eq!(notes.len(), 396);
    assert!(
        notes
            .windows(2)
            .all(|p| p[0]["start"].as_u64().unwrap() < p[1]["start"].as_u64().unwrap())
    );
    // 31% swing delays each offbeat by 149 ticks, including bar 64's last eighth.
    assert_eq!(notes[1]["start"], 629);
    assert_eq!(
        notes[395],
        json!({"start":245429,"duration":297,"key":68,"velocity":78})
    );
    midi
}

fn fixture(dir: &Path, future: bool) -> anyhow::Result<Studio> {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
    let mut file: Value = serde_json::from_slice(&fs::read(examples.join("Afterglow.rizz.json"))?)?;
    let project = &mut file["project"];
    project["media"] = json!([project["media"][0]]);
    project["media"][0]["abs_path"] = json!(examples.join("break.wav").canonicalize()?);
    project["tracks"] = json!([project["tracks"][0]]);
    let track = &mut project["tracks"][0];
    track["clips"] = json!([track["clips"][0]]);
    let clip = &mut track["clips"][0];
    clip["length_ticks"] = json!(64 * BAR);
    clip["org.rizzdaw.pattern"] = json!({"version":1,"instrument":"synth","midi":lead()});
    if future {
        clip["org.rizzdaw.pattern"]["midi"]["notes"][395]["future"] = json!([1, 2]);
    }
    let path = dir.join("Lead.rizz.json");
    fs::write(&path, serde_json::to_vec(&file)?)?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.select_clip(0, 0);
    Ok(s)
}

fn spaced(rt: &Runtime<Studio>, prefix: &str) {
    let mut rects: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
        .map(|e| e.rect)
        .collect();
    rects.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert!(rects.len() >= 2, "{prefix}");
    for pair in rects.windows(2) {
        assert!(pair[0][0] + pair[0][2] + 2. <= pair[1][0], "{pair:?}");
    }
}

fn hosts(mut s: Studio, writable: bool) -> anyhow::Result<Runtime<Studio>> {
    s.ui_zoom = 1.;
    s.layout = Default::default();
    s.layout.bottom_tab = crate::layout::BottomTab::Editor;
    s.layout.bottom_open = true;
    s.layout.float_editor = false;
    s.layout.bottom_height_editor = 420.;
    s.switch(Page::Arrange);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    let check = |rt: &mut Runtime<Studio>| -> anyhow::Result<()> {
        // Each host must reveal and select the attack itself, not inherit a hit.
        rt.update(|s, _| {
            s.notes.window = None;
            s.notes.selected = None;
        });
        rt.frame(0.016);
        rt.settle_all();
        assert_eq!(rt.find("notes-grid").is_some(), writable);
        assert_eq!(rt.find("notes-overview").is_some(), !writable);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("396 notes")))
        );
        spaced(rt, "notes-ruler-");
        if writable {
            select_last(rt)?;
        }
        Ok(())
    };
    check(&mut rt)?;
    #[cfg(feature = "workspace-experimental")]
    {
        rt.update(|s, _| {
            crate::workspace::open(s);
            s.switch(Page::Notes);
        });
        assert!(crate::workspace::mounted(
            &rt.state,
            crate::workspace::Panel::Notes
        ));
        check(&mut rt)?;
    }
    rt.update(|s, _| {
        s.layout.bottom_open = false;
        s.switch(Page::Notes);
    });
    assert!(rt.state.page == Page::Notes);
    check(&mut rt)?;
    Ok(rt)
}

fn select_last(rt: &mut Runtime<Studio>) -> anyhow::Result<()> {
    let original = current(&rt.state).unwrap().clone();
    let grid = Controller::midi_grid(&original)?;
    assert_eq!((grid.bars, grid.step, grid.notes.len()), (64, 480, 396));
    let last = grid.notes[395];
    assert_eq!(last.start, 63 * BAR + 3509);
    rt.update(|s, _| reveal_note(s, &original, last.start, last.key));
    rt.frame(0.016);
    rt.settle_all();
    spaced(rt, "notes-ruler-");
    let base = rt.state.notes.window.unwrap().start();
    rt.click(&note_cell_key(
        original.id(),
        last.key,
        last.start,
        base,
        grid.step,
    ));
    rt.frame(0.016);
    assert_eq!(selected_note_index(&rt.state, &original), Some(395));
    Ok(())
}

#[test]
fn swung_lead_is_editable_through_bar_64_in_all_hosts() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = hosts(fixture(dir.path(), false)?, true)?;
    round_trip(&mut rt.state)
}

fn round_trip(s: &mut Studio) -> anyhow::Result<()> {
    let source = current(s).unwrap().clone();
    let mut fields: Value = serde_json::from_str(source.passthrough().as_json().unwrap())?;
    assert_eq!(fields["org.rizzdaw.pattern"]["midi"], lead());
    let ctl = &mut s.song.ctl;
    assert_eq!(ctl.midi_window(&source), 0..64 * BAR);
    let before = ctl.project().clone();
    ctl.set_note_velocity(&source, 395, 101)?;
    let after = ctl.project().clone();
    assert_ne!(before, after);
    assert!(ctl.undo()?);
    assert_eq!(ctl.project(), &before);
    assert!(ctl.redo()?);
    assert_eq!(ctl.project(), &after);
    let saved = Controller::open(ctl.save_copy()?, true)?;
    let edited = &saved.project().tracks()[s.track].clips()[0];
    fields["org.rizzdaw.pattern"]["midi"]["notes"][395]["velocity"] = json!(101);
    assert_eq!(
        serde_json::from_str::<Value>(edited.passthrough().as_json().unwrap())?,
        fields
    );
    assert_eq!(edited.media(), source.media());
    Ok(())
}

#[test]
fn future_rows_have_no_edit_surface_and_reject_stale_writes() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let s = fixture(dir.path(), true)?;
    let before = s.song.doc().clone();
    let mut rt = hosts(s, false)?;
    assert!(rt.find("notes-toolbar").is_none());
    let clip = current(&rt.state).unwrap().clone();
    assert!(
        rt.state
            .song
            .ctl
            .set_note_velocity(&clip, 395, 100)
            .is_err()
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    let saved = Controller::open(rt.state.song.ctl.save_copy()?, true)?;
    let reopened = &saved.project().tracks()[0].clips()[0];
    let fields: Value = serde_json::from_str(reopened.passthrough().as_json().unwrap())?;
    assert_eq!(
        fields["org.rizzdaw.pattern"]["midi"]["notes"][395]["future"],
        json!([1, 2])
    );
    Ok(())
}

#[test]
fn editor_detail_labels_continue_past_bar_32_at_1080p() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = Runtime::new(
        fixture(dir.path(), false)?,
        |s, _: &mut Cx<Studio>| Palette::new(s.style, 1920., 1080., 1.).detail(s, 1460., 320.),
        (1460., 320.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    spaced(&rt, "detail-ruler-");
    assert!(rt.find("detail-ruler-192").is_some());
    Ok(())
}

fn cli_lead(state: &Value) -> &Value {
    let track = state["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|track| track["name"] == "Lead")
        .expect("CLI Lead track");
    assert_eq!(track["clips"].as_array().unwrap().len(), 1);
    &track["clips"][0]
}

#[test]
#[ignore = "Set RIZZDAW_CLI to the local CLI executable for a full new-song/apply round trip"]
fn actual_cli_apply_396_notes_round_trip() -> anyhow::Result<()> {
    let cli = fs::canonicalize(std::env::var_os("RIZZDAW_CLI").expect("RIZZDAW_CLI"))?;
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let song = dir.path().join("Song");
    let run = |args: &[&str]| -> anyhow::Result<Value> {
        let out = std::process::Command::new(&cli)
            .current_dir(dir.path())
            .args(args)
            .output()?;
        anyhow::ensure!(out.status.success(), "{args:?}: {out:?}");
        let reply: Value = serde_json::from_slice(&out.stdout)?;
        assert_eq!(reply["version"], 1);
        assert_eq!(reply["ok"], true);
        Ok(reply)
    };
    let created = run(&[
        "new-song", "Song", "--bars", "64", "--scale", "minor", "--swing", "31",
    ])?;
    assert_eq!(created["bars"], 64);
    let original = run(&["inspect", "Song/Song.rizz"])?;
    assert_eq!(original["revision"], created["revision"]);
    let starter = cli_lead(&original);
    assert_eq!(starter["midi"], starter_lead());
    let expected = lead();
    let action = json!({"op":"notes","track":"Lead","notes":expected["notes"]});
    let recipe = json!({"version":1,"revision":created["revision"],"actions":[action]});
    fs::write(dir.path().join("recipe.json"), serde_json::to_vec(&recipe)?)?;
    let applied = run(&["apply", "Song/Song.rizz", "recipe.json", "Song/Edited.rizz"])?;
    assert_eq!(applied["dry_run"], false);
    assert_eq!(applied["changed"], true);
    assert_eq!(applied["source_revision"], original["revision"]);
    assert_eq!(cli_lead(&applied["state"])["midi"], expected);
    let saved = run(&["inspect", "Song/Edited.rizz"])?;
    assert_eq!(saved["revision"], applied["revision"]);
    let edited = cli_lead(&saved);
    assert_eq!(edited["media"], starter["media"]);
    assert_eq!(edited["midi_summary"]["note_count"], 396);
    assert_eq!(edited["midi"], expected);
    let mut s = Studio::new(crate::Score::load(&song.join("Edited.rizz"), true)?);
    let lane = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.name() == "Lead")
        .unwrap();
    s.select_clip(lane, 0);
    let mut rt = hosts(s, true)?;
    round_trip(&mut rt.state)
}
