//! Independent MIDI choice for a verified audio crop. Neither selection nor
//! printing changes the typed phrase. The instrument's usual worker stamp
//! protects the same document revision and clock through WAV handoff.
use super::{Origin, Studio, Tokens, button, editor, print, report, workspace};
use crate::design::CAPTION;
use rizz_core::{ClipId, ProjectId, TrackId};
use rune::{El, row, text};

pub(super) struct Choice {
    session: ProjectId,
    document: u64,
    rate: u32,
    source: String,
    owner: TrackId,
    clip: ClipId,
    label: String,
    playable: bool,
    frozen: bool,
}

pub(super) fn restore(s: &mut Studio) {
    let Some(capture) = &s.grain_panel.capture else {
        return;
    };
    let Origin::Clip { selection, .. } = &capture.origin else {
        return;
    };
    let Some(recipe) = &selection.recipe else {
        return;
    };
    let super::Performance::Region(donor) = &recipe.performance else {
        return;
    };
    let rate = s.song.ctl.render_rate();
    s.grain_panel.instrument.donor = Some(Choice {
        session: s.session_id,
        document: s.song.ctl.document_revision(),
        rate,
        source: capture.original.key.clone(),
        owner: donor.track,
        clip: donor.clip,
        label: if recipe.rate == rate {
            format!("Saved MIDI · {} notes", recipe.events.len())
        } else {
            format!("Snapshot needs {} Hz", recipe.rate)
        },
        playable: recipe.rate == rate,
        frozen: true,
    });
}

pub(super) fn snapshot(s: &Studio) -> Option<&super::Recipe> {
    selected(s).filter(|c| c.frozen)?;
    let Origin::Clip { selection, .. } = &s.grain_panel.capture.as_ref()?.origin else {
        return None;
    };
    selection.recipe.as_deref()
}

fn selected(s: &Studio) -> Option<&Choice> {
    let capture = s.grain_panel.capture.as_ref()?;
    s.grain_panel.instrument.donor.as_ref().filter(|c| {
        c.session == s.session_id
            && c.document == s.song.ctl.document_revision()
            && c.rate == s.song.ctl.render_rate()
            && c.source == capture.original.key
            && capture.current(s)
    })
}

pub(super) fn target(s: &Studio) -> Option<(TrackId, ClipId)> {
    selected(s)
        .filter(|c| c.playable)
        .map(|c| (c.owner, c.clip))
}

fn available(s: &Studio, revision: u64) -> bool {
    let state = &s.grain_panel;
    editor::current(s, revision)
        && workspace::mounted(s, workspace::Panel::Grains)
        && !state.instrument.busy()
        && !state.loader.waiting()
        && !state.editing()
        && state.ui.drag.is_none()
        && !s.song.ctl.browser_import_active()
}

pub(super) fn choose(s: &mut Studio, revision: u64) {
    if !available(s, revision) {
        return;
    }
    let Some(capture) = s
        .grain_panel
        .capture
        .as_ref()
        .filter(|c| matches!(c.origin, Origin::Clip { .. }))
    else {
        return;
    };
    let current = selected(s).filter(|c| !c.frozen).map(|c| c.clip);
    // Walk only on an explicit press. The overview can suggest candidates,
    // never supply timing, pitch or velocity to the printer.
    let regions = s
        .song
        .doc()
        .tracks()
        .iter()
        .enumerate()
        .flat_map(|(ti, track)| {
            track
                .clips()
                .iter()
                .enumerate()
                .map(move |(ci, clip)| (ti, track, ci, clip))
        });
    let mut candidates = regions.filter(|(_, _, _, clip)| {
        !s.song.events(clip).is_empty() && rizz_engine::freeze::has_pattern(clip)
    });
    let Some(first) = candidates.next() else {
        s.notice = "Grain · add notes to a MIDI region first".into();
        return;
    };
    let (ti, track, ci, clip) = if let Some(id) = current {
        std::iter::once(first)
            .chain(candidates)
            .skip_while(|(_, _, _, clip)| clip.id() != id)
            .nth(1)
            .unwrap_or(first)
    } else {
        first
    };
    let owner = track.id();
    let id = clip.id();
    let result = print::region_notes(&s.song.ctl, owner, id);
    let detail = match &result {
        Ok(notes) => format!("{} notes", notes.len()),
        Err(error) => error.to_string(),
    };
    let label = format!(
        "T{} · clip {} · {detail} · {} · {}",
        ti + 1,
        ci + 1,
        track.name(),
        clip.name()
    );
    s.notice = format!("Grain · {label}");
    s.grain_panel.instrument.donor = Some(Choice {
        session: s.session_id,
        document: s.song.ctl.document_revision(),
        rate: s.song.ctl.render_rate(),
        source: capture.original.key.clone(),
        owner,
        clip: id,
        label,
        playable: result.is_ok(),
        frozen: false,
    });
}

fn submit(s: &mut Studio, revision: u64, target: Option<ClipId>) {
    if !available(s, revision) {
        return;
    }
    let Some(c) = selected(s).filter(|c| c.playable && Some(c.clip) == target) else {
        return;
    };
    let request = super::PrintSource::Region(c.owner, c.clip);
    if let Err(error) = super::start_for(s, revision, Some(request)) {
        report(s, error);
    }
}

pub(super) fn view(s: &Studio, t: Tokens, width: f32, revision: u64) -> El {
    let choice = selected(s);
    let target = choice.map(|c| c.clip);
    let disabled = !available(s, revision);
    let conflict = super::import_conflict(s);
    let label = choice.map_or("Use project notes", |c| c.label.as_str());
    let pick = button(t, "grain-donor-next", if choice.is_some_and(|c| !c.frozen) { "Next MIDI" } else { "Pick MIDI" },
        "Cycle through project MIDI regions without changing the selected audio", 84.,
        move |s| choose(s, revision))
        .disabled(disabled).press_on_return()
        .help("Choose notes from another region. Press again to cycle. The original tracks keep playing unless muted.");
    let face = if s.grain_panel.instrument.printing_region() {
        "Printing…"
    } else {
        "MIDI → WAV"
    };
    let print = button(t, "grain-donor-print", face, "Print selected MIDI region through this crop to a new audio track at the playhead", 98.,
        move |s| submit(s, revision, target))
        .disabled(disabled || conflict.is_some() || !choice.is_some_and(|c| c.playable)).press_on_return()
        .help(conflict.unwrap_or("Dry WAV at the playhead. Last note wins; pitch including trim is limited to ±24 st. Up to 4096 notes and 30 s, ending after the last note’s 80 ms release."));
    // Keep keyboard focus on Next as the choice changes. Rune resolves a held
    // press by path, so only Print must move to a new path for each target.
    row()
        .key(format!(
            "grain-donor-{}-{revision}-{}",
            s.session_id,
            s.song.ctl.render_rate()
        ))
        .size(width, 28.)
        .gap(6.)
        .center_y()
        .child(pick)
        .child(
            text(label.to_owned())
                .font(CAPTION)
                .color(t.secondary)
                .w(width - 194.)
                .truncate()
                .help(label.to_owned()),
        )
        .child(
            row()
                .key(format!(
                    "grain-donor-target-{target:?}-{}",
                    choice.is_some_and(|c| c.frozen)
                ))
                .size(98., 28.)
                .child(print),
        )
}

#[cfg(test)]
#[test]
fn region_buttons_preserve_audio_selection_and_print_only_the_chosen_notes() -> anyhow::Result<()> {
    use super::{Output, project};
    use crate::workspace_ui::{Host, Intent};
    use rizzdaw_rune::controller::MidiNote;
    use std::time::{Duration, Instant};

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("Region.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    song.ctl.set_tempo(120.)?;
    let audio = dir.path().join("Source.wav");
    let mut wav = hound::WavWriter::create(
        &audio,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for _ in 0..4800 {
        wav.write_sample(2048i16)?;
    }
    wav.finalize()?;
    let source = song.doc().tracks()[0].id();
    let input = song.ctl.import_audio(&audio, source, 0)?;
    let owner = song.ctl.add_track("Notes")?;
    let take = |start| {
        vec![MidiNote {
            start,
            duration: 480,
            key: 60,
            velocity: 100,
        }]
    };
    let a = song.ctl.record_midi(owner, 0, take(0))?;
    let b = song.ctl.record_midi(owner, 3840, take(240))?;
    // B has a 120-tick leading rest after slip, then a right-trimmed gate.
    song.ctl
        .trim_clip(b, rizz_core::edit::TrimEdge::End, 500 - 3840)?;
    song.ctl.slip_clip(b, 120)?;
    song.reindex();
    let before = song.doc().clone();
    let depth = song.ctl.undo_stack().undo_len();
    let mut s = Studio::new(song);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    s.select_clip(0, 0);
    workspace::open(&mut s);
    s.emit(Intent::ActivateTab {
        tab: workspace::Panel::Grains.key().into(),
    });
    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let revision = s.grain_panel.revision;
    s.grain_panel.instrument.phrase.text = "unfinished:".into();
    let mut rt = rune::Runtime::new(
        s,
        |s: &Studio, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 320.),
        (760., 320.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.click("grain-donor-next");
    rt.frame(0.016);
    assert_eq!(selected(&rt.state).unwrap().clip, a);
    // A press held over A cannot authorize B on release, even at the same pixel.
    let (x, y) = rt.find("grain-donor-print").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.update(|s, tx| {
        choose(s, revision);
        tx.instant();
    });
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(selected(&rt.state).unwrap().clip, b);
    submit(&mut rt.state, revision, Some(a));
    assert!(!rt.state.grain_panel.instrument.busy());
    rt.click("grain-donor-print");
    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    assert!(job.stamp.current(&rt.state));
    let Output::Printed(file, _) = job.handle.join().unwrap()? else {
        panic!("expected print")
    };
    assert_eq!(
        hound::WavReader::open(file.import_path()?)?.duration(),
        12_500 + 3840
    );
    assert_eq!(rt.state.selected().unwrap().id(), input);
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, "unfinished:");
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert!(rt.state.song.ctl.undo()?);
    assert!(selected(&rt.state).is_none() && !job.stamp.current(&rt.state));
    submit(&mut rt.state, revision, Some(b));
    assert!(!rt.state.grain_panel.instrument.busy());
    Ok(())
}

#[cfg(test)]
#[test]
fn trimmed_midi_donor_verifies_two_tempo_onsets_overlaps_rests_and_rejects_stale_donor_change()
-> anyhow::Result<()> {
    use super::{Output, project};
    use crate::workspace_ui::{Host, Intent};
    use rizzdaw_rune::controller::MidiNote;
    use std::time::{Duration, Instant};

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("DonorTempos.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    song.ctl.set_tempo(120.)?;
    let audio = dir.path().join("Source.wav");
    let mut wav = hound::WavWriter::create(
        &audio,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for _ in 0..9600 {
        wav.write_sample(2048i16)?;
    }
    wav.finalize()?;
    let source = song.doc().tracks()[0].id();
    song.ctl.import_audio(&audio, source, 0)?;
    let owner = song.ctl.add_track("Donor Notes")?;

    // Donor A: left-trim crossing (0..600), overlapping note (480..960), rest (960..1200),
    // and right-trim crossing (1200..1800). After left slip 240 and clip length 1200:
    //   Note 1: 0..360 ticks (key 60, vel 64)
    //   Note 2: 240..720 ticks (key 64, vel 110) — overlaps Note 1 on 240..360
    //   Rest:   720..960 ticks
    //   Note 3: 960..1200 ticks (key 67, vel 40) — clipped at right trim edge 1200
    let donor_a_notes = vec![
        MidiNote {
            start: 0,
            duration: 600,
            key: 60,
            velocity: 64,
        },
        MidiNote {
            start: 480,
            duration: 480,
            key: 64,
            velocity: 110,
        },
        MidiNote {
            start: 1200,
            duration: 600,
            key: 67,
            velocity: 40,
        },
    ];
    let donor_a = song.ctl.record_midi(owner, 0, donor_a_notes)?;
    let clip_len = song
        .doc()
        .track(owner)
        .unwrap()
        .clip(donor_a)
        .unwrap()
        .length()
        .get();
    song.ctl
        .trim_clip(donor_a, rizz_core::edit::TrimEdge::End, 1200 - clip_len)?;
    song.ctl.slip_clip(donor_a, 240)?;

    let donor_b = song.ctl.record_midi(
        owner,
        3840,
        vec![MidiNote {
            start: 0,
            duration: 480,
            key: 72,
            velocity: 90,
        }],
    )?;
    song.reindex();

    let orig_clip_a = song
        .doc()
        .track(owner)
        .unwrap()
        .clip(donor_a)
        .unwrap()
        .clone();

    // 1. Verify exact onset/end frames and velocities at 120 BPM (25 frames/tick at 48 kHz).
    let notes_120 = print::region_notes(&song.ctl, owner, donor_a)?;
    assert_eq!(notes_120.len(), 3);
    assert_eq!(
        notes_120
            .iter()
            .map(|n| (n.pitch, n.start, n.end))
            .collect::<Vec<_>>(),
        [(60, 0, 9_000), (64, 6_000, 18_000), (67, 24_000, 30_000)]
    );
    assert!((notes_120[0].velocity - 64. / 127.).abs() < 1e-6);
    assert!((notes_120[1].velocity - 110. / 127.).abs() < 1e-6);
    assert!((notes_120[2].velocity - 40. / 127.).abs() < 1e-6);
    assert!(notes_120[1].start < notes_120[0].end, "expected overlap");
    assert!(notes_120[2].start > notes_120[1].end, "expected rest gap");

    // Mount Studio at 120 BPM and verify rendered print duration matches 30_000 + tail (3840).
    let mut s = Studio::new(song);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    s.select_clip(0, 0);
    workspace::open(&mut s);
    s.emit(Intent::ActivateTab {
        tab: workspace::Panel::Grains.key().into(),
    });
    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    s.grain_panel.instrument.phrase.text = "60:72 - 64:96".into();

    let rev_120 = s.grain_panel.revision;
    choose(&mut s, rev_120);
    assert_eq!(selected(&s).unwrap().clip, donor_a);
    submit(&mut s, rev_120, Some(donor_a));
    let job_120 = s.grain_panel.instrument.job.take().unwrap();
    let Output::Printed(file_120, _) = job_120.handle.join().unwrap()? else {
        anyhow::bail!("expected 120 BPM print");
    };
    let wav_120 = hound::WavReader::open(file_120.import_path()?)?;
    assert_eq!(wav_120.duration(), 30_000 + 3840);

    // 2. Change tempo to 90 BPM (100/3 frames/tick at 48 kHz) and verify exact scaled frames + print duration.
    //    `source_offset` stays 6_000 frames (slipped at 120 BPM) while note ticks and clip length (1200 ticks = 40_000 frames) scale to 90 BPM:
    //    Note 1: max(0, 0 - 6_000)..(20_000 - 6_000) = 0..14_000
    //    Note 2: (16_000 - 6_000)..(32_000 - 6_000) = 10_000..26_000
    //    Note 3: (40_000 - 6_000)..min(60_000 - 6_000, 40_000) = 34_000..40_000
    s.song.ctl.set_tempo(90.)?;
    s.song.reindex();
    let notes_90 = print::region_notes(&s.song.ctl, owner, donor_a)?;
    assert_eq!(
        notes_90
            .iter()
            .map(|n| (n.pitch, n.start, n.end))
            .collect::<Vec<_>>(),
        [(60, 0, 14_000), (64, 10_000, 26_000), (67, 34_000, 40_000)]
    );
    assert!((notes_90[0].velocity - 64. / 127.).abs() < 1e-6);
    assert!((notes_90[1].velocity - 110. / 127.).abs() < 1e-6);
    assert!((notes_90[2].velocity - 40. / 127.).abs() < 1e-6);

    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let rev_90 = s.grain_panel.revision;
    choose(&mut s, rev_90);
    assert_eq!(selected(&s).unwrap().clip, donor_a);
    submit(&mut s, rev_90, Some(donor_a));
    let job_90 = s.grain_panel.instrument.job.take().unwrap();
    let Output::Printed(file_90, _) = job_90.handle.join().unwrap()? else {
        anyhow::bail!("expected 90 BPM print");
    };
    let wav_90 = hound::WavReader::open(file_90.import_path()?)?;
    assert_eq!(wav_90.duration(), 40_000 + 3840);

    // 3. Change donor during print preparation: reject stale print, retain typed phrase, keep Donor A immutable.
    let before = s.song.doc().clone();
    submit(&mut s, rev_90, Some(donor_a));
    let stale_job = s.grain_panel.instrument.job.take().unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while !stale_job.handle.is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Switch donor to B before delivering stale_job completion.
    choose(&mut s, rev_90);
    assert_eq!(selected(&s).unwrap().clip, donor_b);
    assert!(!stale_job.stamp.current(&s));
    super::finish(&mut s, stale_job)?;
    assert!(!s.song.ctl.browser_import_active());
    assert!(
        s.notice.contains("target changed, import skipped"),
        "{}",
        s.notice
    );
    assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
    assert_eq!(s.grain_panel.instrument.phrase.text, "60:72 - 64:96");
    let after_clip_a = s.song.doc().track(owner).unwrap().clip(donor_a).unwrap();
    assert_eq!(after_clip_a, &orig_clip_a);
    let after_notes_90 = print::region_notes(&s.song.ctl, owner, donor_a)?;
    assert_eq!(
        after_notes_90
            .iter()
            .map(|n| (n.pitch, n.start, n.end, n.velocity.to_bits()))
            .collect::<Vec<_>>(),
        notes_90
            .iter()
            .map(|n| (n.pitch, n.start, n.end, n.velocity.to_bits()))
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn frozen_donor_recall_survives_tempo_change_and_donor_removal_with_exact_pcm_reprint()
-> anyhow::Result<()> {
    use super::{Output, project};
    use rizzdaw_rune::controller::MidiNote;
    use std::time::{Duration, Instant};

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("FrozenDonor.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    let source = dir.path().join("Source.wav");
    let mut wav = hound::WavWriter::create(
        &source,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..48_000 {
        let s = ((std::f32::consts::TAU * 220.0 * (i as f32 / 48_000.0)).sin() * 14000.0) as i16;
        wav.write_sample(s)?;
    }
    wav.finalize()?;

    let audio_track = song.doc().tracks()[0].id();
    song.ctl.import_audio(&source, audio_track, 0)?;
    let donor_track = song.ctl.add_track("Donor MIDI")?;
    let donor_clip = song.ctl.record_midi(
        donor_track,
        0,
        vec![
            MidiNote {
                start: 0,
                duration: 240,
                key: 60,
                velocity: 96,
            },
            MidiNote {
                start: 480,
                duration: 240,
                key: 67,
                velocity: 112,
            },
        ],
    )?;
    song.ctl.set_tempo(120.0)?;
    song.reindex();

    let mut s = Studio::new(song);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    s.select_clip(0, 0);
    workspace::open(&mut s);
    workspace::activate_editor(&mut s, workspace::Panel::Grains);
    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }

    // 1. Pick donor and print at 120 BPM; import the printed take so it carries the frozen recipe.
    let rev = s.grain_panel.revision;
    choose(&mut s, rev);
    assert_eq!(selected(&s).unwrap().clip, donor_clip);
    submit(&mut s, rev, Some(donor_clip));
    let job = s.grain_panel.instrument.job.take().unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while !job.handle.is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    super::finish(&mut s, job)?;
    let until = Instant::now() + Duration::from_secs(15);
    let take_done = loop {
        assert!(Instant::now() < until, "print import timed out");
        if let rizzdaw_rune::controller::BrowserImportPoll::Finished(res) =
            s.song.ctl.poll_browser_import()
        {
            break res.map_err(|e| anyhow::anyhow!(e))?;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    s.song.reindex();
    let pcm_120: Vec<f32> = hound::WavReader::open(&take_done.path)?
        .samples::<f32>()
        .collect::<std::result::Result<_, _>>()?;
    assert!(pcm_120.iter().any(|v| v.abs() > 1e-4));

    // 2. Change project tempo to 150 BPM, delete donor clip, save & cold reopen.
    s.song.ctl.set_tempo(150.0)?;
    s.song.ctl.delete_clip(donor_clip)?;
    let saved = dir.path().join("FrozenDonorSaved.rizz");
    s.song.ctl.save_as(&saved)?;

    let reopened_song = crate::Score::load(&saved, true)?;
    assert!((reopened_song.doc().tempo().get() - 150.0).abs() < 1e-6);
    assert!(
        reopened_song
            .doc()
            .track(donor_track)
            .unwrap()
            .clip(donor_clip)
            .is_none()
    );
    let take_ti = reopened_song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == take_done.track)
        .unwrap();
    let take_ci = reopened_song.doc().tracks()[take_ti]
        .clips()
        .iter()
        .position(|c| c.id() == take_done.clip)
        .unwrap();

    let mut s2 = Studio::new(reopened_song);
    s2.switch(crate::Page::Arrange);
    s2.layout = Default::default();
    s2.select_clip(take_ti, take_ci);
    workspace::open(&mut s2);
    workspace::activate_editor(&mut s2, workspace::Panel::Grains);

    // 3. Recall printed take via UI `grain-recall` button -> frozen donor snapshot restored.
    let mut rt = rune::Runtime::new(
        s2,
        |s: &Studio, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 460.),
        (760., 460.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.016);
    assert!(rt.find("grain-recall").is_some());
    rt.click("grain-recall");
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.grain_panel.loader.waiting() {
        project::poll(&mut rt.state);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    rt.frame(0.016);

    let choice = selected(&rt.state).expect("frozen donor must be restored on recall");
    assert!(choice.frozen);
    assert!(choice.playable);
    assert_eq!(choice.label, "Saved MIDI · 2 notes");
    let snap = snapshot(&rt.state).expect("frozen recipe snapshot must be present");
    assert_eq!(snap.events.len(), 2);

    // 4. Reprint unchanged frozen donor at 90 BPM with donor removed -> exact bit-for-bit PCM parity.
    let rev2 = rt.state.grain_panel.revision;
    let frozen_clip = choice.clip;
    submit(&mut rt.state, rev2, Some(frozen_clip));
    let job_reprint = rt.state.grain_panel.instrument.job.take().unwrap();
    let Output::Printed(file_reprint, _) = job_reprint.handle.join().unwrap()? else {
        anyhow::bail!("expected frozen reprint");
    };
    let pcm_reprint: Vec<f32> = hound::WavReader::open(file_reprint.import_path()?)?
        .samples::<f32>()
        .collect::<std::result::Result<_, _>>()?;
    assert_eq!(
        pcm_reprint, pcm_120,
        "frozen donor reprint must reproduce exact 120 BPM PCM despite 90 BPM tempo and deleted donor"
    );

    // 5. Choosing a new live MIDI donor at 90 BPM unfreezes the snapshot and renders different PCM.
    let live_track = rt.state.song.ctl.add_track("Live 90 BPM")?;
    let live_clip = rt.state.song.ctl.record_midi(
        live_track,
        0,
        vec![MidiNote {
            start: 0,
            duration: 240,
            key: 72,
            velocity: 100,
        }],
    )?;
    rt.state.song.reindex();
    project::request(&mut rt.state);
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.grain_panel.loader.waiting() {
        project::poll(&mut rt.state);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let rev3 = rt.state.grain_panel.revision;
    choose(&mut rt.state, rev3);
    let live_choice = selected(&rt.state).unwrap();
    assert!(!live_choice.frozen);
    assert_eq!(live_choice.clip, live_clip);
    assert!(snapshot(&rt.state).is_none());
    submit(&mut rt.state, rev3, Some(live_clip));
    let job_live = rt.state.grain_panel.instrument.job.take().unwrap();
    let Output::Printed(file_live, _) = job_live.handle.join().unwrap()? else {
        anyhow::bail!("expected live 90 BPM print");
    };
    let pcm_live: Vec<f32> = hound::WavReader::open(file_live.import_path()?)?
        .samples::<f32>()
        .collect::<std::result::Result<_, _>>()?;
    assert_ne!(pcm_live, pcm_120);
    Ok(())
}

#[test]
fn frozen_donor_reprint_undo_redo_and_cold_reopen_preserves_original_take_and_both_channels()
-> anyhow::Result<()> {
    use super::super::project;
    use anyhow::Context;
    use rizzdaw_rune::controller::MidiNote;
    use std::time::{Duration, Instant};

    let read_stereo = |p: &std::path::Path| -> anyhow::Result<(Vec<f32>, Vec<f32>)> {
        let mut r = hound::WavReader::open(p)?;
        assert_eq!(r.spec().channels, 2);
        let samples: Vec<f32> = r.samples::<f32>().collect::<std::result::Result<_, _>>()?;
        let l: Vec<f32> = samples.iter().step_by(2).copied().collect();
        let r_ch: Vec<f32> = samples.iter().skip(1).step_by(2).copied().collect();
        assert_eq!(l.len(), r_ch.len());
        Ok((l, r_ch))
    };

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("I23FrozenUndoRedo.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    let source = dir.path().join("StereoSource.wav");
    let mut wav = hound::WavWriter::create(
        &source,
        hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..24_000 {
        let t = i as f32 / 48_000.0;
        let left = ((std::f32::consts::TAU * 220.0 * t).sin() * 14_000.0) as i16;
        let right = ((std::f32::consts::TAU * 330.0 * t).sin() * 10_000.0) as i16;
        wav.write_sample(left)?;
        wav.write_sample(right)?;
    }
    wav.finalize()?;

    let audio_track = song.doc().tracks()[0].id();
    song.ctl.import_audio(&source, audio_track, 0)?;
    let donor_track = song.ctl.add_track("Donor MIDI")?;
    let donor_clip = song.ctl.record_midi(
        donor_track,
        0,
        vec![
            MidiNote {
                start: 0,
                duration: 240,
                key: 60,
                velocity: 96,
            },
            MidiNote {
                start: 480,
                duration: 240,
                key: 67,
                velocity: 112,
            },
        ],
    )?;
    song.ctl.set_tempo(120.0)?;
    song.reindex();

    let mut s = Studio::new(song);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    s.select_clip(0, 0);
    workspace::open(&mut s);
    workspace::activate_editor(&mut s, workspace::Panel::Grains);
    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }

    // 1. Print take 1 from donor at 120 BPM.
    let rev = s.grain_panel.revision;
    choose(&mut s, rev);
    submit(&mut s, rev, Some(donor_clip));
    let job1 = s.grain_panel.instrument.job.take().unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while !job1.handle.is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    super::finish(&mut s, job1)?;
    let until = Instant::now() + Duration::from_secs(15);
    let take1 = loop {
        assert!(Instant::now() < until, "take1 import timed out");
        if let rizzdaw_rune::controller::BrowserImportPoll::Finished(res) =
            s.song.ctl.poll_browser_import()
        {
            break res.map_err(|e| anyhow::anyhow!(e))?;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    s.song.reindex();
    let (l1, r1) = read_stereo(&take1.path)?;
    assert!(l1.iter().all(|v| v.is_finite()) && r1.iter().all(|v| v.is_finite()));
    assert!(l1.iter().any(|v| v.abs() > 1e-4));
    assert!(r1.iter().any(|v| v.abs() > 1e-4));
    assert_ne!(l1, r1, "asymmetric stereo channels must remain distinct");

    // 2. Delete donor clip, change tempo to 150 BPM, save & cold reopen.
    s.song.ctl.set_tempo(150.0)?;
    s.song.ctl.delete_clip(donor_clip)?;
    let saved1 = dir.path().join("I23AfterDelete.rizz");
    s.song.ctl.save_as(&saved1)?;
    drop(s);

    let reopened1 = crate::Score::load(&saved1, true)?;
    let take1_ti = reopened1
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == take1.track)
        .unwrap();
    let take1_ci = reopened1.doc().tracks()[take1_ti]
        .clips()
        .iter()
        .position(|c| c.id() == take1.clip)
        .unwrap();
    let mut s2 = Studio::new(reopened1);
    s2.switch(crate::Page::Arrange);
    s2.layout = Default::default();
    s2.select_clip(take1_ti, take1_ci);
    workspace::open(&mut s2);
    workspace::activate_editor(&mut s2, workspace::Panel::Grains);

    // 3. Recall frozen donor and import an independent reprint (take 2).
    let mut rt = rune::Runtime::new(
        s2,
        |s: &Studio, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 460.),
        (760., 460.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.016);
    rt.click("grain-recall");
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.grain_panel.loader.waiting() {
        project::poll(&mut rt.state);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    rt.frame(0.016);
    let choice_clip = {
        let choice = selected(&rt.state).expect("frozen donor missing");
        assert!(choice.frozen);
        choice.clip
    };
    let rev2 = rt.state.grain_panel.revision;
    submit(&mut rt.state, rev2, Some(choice_clip));
    let job2 = rt.state.grain_panel.instrument.job.take().unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while !job2.handle.is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    super::finish(&mut rt.state, job2)?;
    let until = Instant::now() + Duration::from_secs(15);
    let take2 = loop {
        assert!(Instant::now() < until, "take2 import timed out");
        if let rizzdaw_rune::controller::BrowserImportPoll::Finished(res) =
            rt.state.song.ctl.poll_browser_import()
        {
            break res.map_err(|e| anyhow::anyhow!(e))?;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    rt.state.song.reindex();
    assert_ne!(take2.clip, take1.clip);
    assert_ne!(take2.path, take1.path);

    // 4. Undo reprint: negative control (take2 removed, original take1 preserved).
    rt.state.song.ctl.undo()?;
    rt.state.song.reindex();
    assert!(
        rt.state
            .song
            .doc()
            .track(take2.track)
            .and_then(|t| t.clip(take2.clip))
            .is_none(),
        "undo must remove reprinted take2"
    );
    assert!(
        rt.state
            .song
            .doc()
            .track(take1.track)
            .and_then(|t| t.clip(take1.clip))
            .is_some(),
        "undo must preserve original take1"
    );

    // 5. Redo reprint, save, and cold reopen -> verify BOTH takes and BOTH stereo channels.
    rt.state.song.ctl.redo()?;
    rt.state.song.reindex();
    let saved2 = dir.path().join("I23AfterRedo.rizz");
    rt.state.song.ctl.save_as(&saved2)?;
    drop(rt);

    let reopened2 = crate::Score::load(&saved2, true)?;
    for (label, track_id, clip_id, fallback) in [
        ("take1", take1.track, take1.clip, &take1.path),
        ("take2", take2.track, take2.clip, &take2.path),
    ] {
        let clip = reopened2
            .doc()
            .track(track_id)
            .and_then(|t| t.clip(clip_id))
            .with_context(|| format!("{label} missing after reopen"))?;
        let media = reopened2
            .doc()
            .media()
            .get(&clip.media())
            .with_context(|| format!("{label} media missing after reopen"))?;
        let resolved = media
            .path_relative()
            .map(|rel| saved2.parent().unwrap().join(rel))
            .unwrap_or_else(|| fallback.clone());
        let (l, r) = read_stereo(&resolved)?;
        assert_eq!(l, l1, "{label} left channel drifted after undo/redo/reopen");
        assert_eq!(
            r, r1,
            "{label} right channel drifted after undo/redo/reopen"
        );
    }
    Ok(())
}
