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

fn choose(s: &mut Studio, revision: u64) {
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
    let current = selected(s).map(|c| c.clip);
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
    let source = capture.original.key.clone();
    s.notice = format!("Grain · {label}");
    if auditioning(s) {
        super::interrupt(s);
    }
    s.grain_panel.instrument.donor = Some(Choice {
        session: s.session_id,
        document: s.song.ctl.document_revision(),
        rate: s.song.ctl.render_rate(),
        source,
        owner,
        clip: id,
        label,
        playable: result.is_ok(),
    });
}

fn auditioning(s: &Studio) -> bool {
    super::ready(s)
        && s.grain_panel
            .instrument
            .ready
            .as_ref()
            .is_some_and(|st| st.region.is_some())
}

fn audition(s: &mut Studio, revision: u64, target: Option<ClipId>) {
    if auditioning(s) {
        super::interrupt(s);
        return;
    }
    if !available(s, revision) {
        return;
    }
    let Some(c) = selected(s).filter(|c| c.playable && Some(c.clip) == target) else {
        return;
    };
    let request = super::PrintSource::AuditionRegion(c.owner, c.clip);
    if let Err(error) = super::start_for(s, revision, Some(request)) {
        report(s, error);
    }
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
    let playing = auditioning(s);
    let conflict = super::import_conflict(s);
    let label = choice.map_or("Use project notes", |c| c.label.as_str());
    let pick = button(t, "grain-donor-next", if choice.is_some() { "Next MIDI" } else { "Pick MIDI" },
        "Cycle through project MIDI regions without changing the selected audio", 84.,
        move |s| choose(s, revision))
        .disabled(disabled).press_on_return()
        .help("Choose notes from another region. Press again to cycle. The original tracks keep playing unless muted.");
    let audition_face = if playing {
        "Stop"
    } else if s.grain_panel.instrument.auditioning_region() {
        "Auditioning…"
    } else {
        "Audition"
    };
    let listen = button(
        t,
        "grain-donor-audition",
        audition_face,
        if playing {
            "Stop MIDI donor audition"
        } else {
            "Audition selected MIDI region through this crop without saving a WAV"
        },
        76.,
        move |s| audition(s, revision, target),
    )
    .disabled(!playing && (disabled || !super::monitor_free(s) || !choice.is_some_and(|c| c.playable)))
    .press_on_return()
    .help("Dry preview of the selected MIDI region through this crop. Retires on Stop, crop edit or donor change.");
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
    // press by path, so only Audition and Print must move to a new path for each target.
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
                .w((width - 276.).max(40.))
                .truncate()
                .help(label.to_owned()),
        )
        .child(
            row()
                .key(format!("grain-donor-target-{target:?}"))
                .gap(6.)
                .child(listen)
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
fn donor_audition_compares_velocity_timing_rest_without_committing_and_retires_on_stop_crop_and_donor_change()
-> anyhow::Result<()> {
    use super::{Output, project};
    use crate::workspace_ui::{Host, Intent};
    use rizzdaw_rune::controller::MidiNote;
    use std::time::{Duration, Instant};

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("DonorAudition.rizz"))?;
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
    for i in 0..9600 {
        wav.write_sample(((i as f32 * 0.08).sin() * 10_000.0) as i16)?;
    }
    wav.finalize()?;
    let source = song.doc().tracks()[0].id();
    let _input = song.ctl.import_audio(&audio, source, 0)?;
    let owner = song.ctl.add_track("Donors")?;

    // Donor A: loud short note at tick 0 (velocity 115, duration 240 ticks).
    let loud_short = song.ctl.record_midi(
        owner,
        0,
        vec![MidiNote {
            start: 0,
            duration: 240,
            key: 60,
            velocity: 115,
        }],
    )?;
    // Donor B: quiet note at tick 0 (velocity 32, duration 240 ticks).
    let quiet_short = song.ctl.record_midi(
        owner,
        3840,
        vec![MidiNote {
            start: 0,
            duration: 240,
            key: 60,
            velocity: 32,
        }],
    )?;
    // Donor C: leading rest of 240 ticks (= 6000 frames @ 120 BPM, 48 kHz) + longer note (480 ticks).
    let rested_long = song.ctl.record_midi(
        owner,
        7680,
        vec![MidiNote {
            start: 240,
            duration: 480,
            key: 64,
            velocity: 100,
        }],
    )?;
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

    let mut rt = rune::Runtime::new(
        s,
        |s: &Studio, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 460.),
        (760., 460.),
        rune::Env::new(true, 1.),
    );
    rt.poll = Some(crate::poll);
    rt.frame(0.);

    let peak = |buf: &[f32]| buf.iter().fold(0.0f32, |m, &x| m.max(x.abs()));

    // Render audition buffers for A, B, and C through the UI button and compare actual PCM.
    let mut capture_audition = |rt: &mut rune::Runtime<Studio>,
                                expected: ClipId|
     -> anyhow::Result<(Vec<f32>, Vec<f32>)> {
        rt.click("grain-donor-next");
        rt.frame(0.016);
        assert_eq!(selected(&rt.state).unwrap().clip, expected);
        rt.click("grain-donor-audition");
        let job = rt.state.grain_panel.instrument.job.take().unwrap();
        assert!(job.stamp.current(&rt.state));
        let Output::Auditioned(aud) = job.handle.join().unwrap()? else {
            panic!("expected Output::Auditioned");
        };
        let (l, r) = aud.samples();
        Ok((l.to_vec(), r.to_vec()))
    };

    let (loud_l, _) = capture_audition(&mut rt, loud_short)?;
    let (quiet_l, _) = capture_audition(&mut rt, quiet_short)?;
    let (rested_l, _) = capture_audition(&mut rt, rested_long)?;

    // 1. Velocity comparison: loud velocity > quiet velocity in rendered PCM.
    let loud_peak = peak(&loud_l);
    let quiet_peak = peak(&quiet_l);
    assert!(
        loud_peak > quiet_peak * 1.5 && quiet_peak > 1e-4,
        "expected loud_peak ({loud_peak}) > 1.5 * quiet_peak ({quiet_peak})"
    );
    // 2. Leading rest comparison: first 5,900 frames of rested_long are exact digital silence,
    //    followed by audible signal after the 6,000-frame (240-tick) attack.
    assert_eq!(peak(&rested_l[..5_900]), 0.0);
    assert!(peak(&rested_l[6_000..]) > 1e-4);
    // 3. Timing comparison: rested_long (240 rest + 480 note) is strictly longer than loud_short (240 note).
    assert!(rested_l.len() > loud_l.len() + 10_000);
    // 4. Non-committing: document pointer & undo stack unchanged.
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    // 5. Full live install + retirement on Stop, crop edit, and donor change.
    let start_and_wait = |rt: &mut rune::Runtime<Studio>| {
        rt.click("grain-donor-audition");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !auditioning(&rt.state) {
            assert!(Instant::now() < deadline, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.frame(0.016);
    };

    // 5a. Retire on Stop button.
    start_and_wait(&mut rt);
    assert!(auditioning(&rt.state));
    rt.click("grain-donor-audition");
    rt.frame(0.016);
    assert!(!auditioning(&rt.state));
    assert!(rt.state.grain_panel.instrument.ready.is_none());

    // 5b. Retire on crop change.
    start_and_wait(&mut rt);
    assert!(auditioning(&rt.state));
    rt.click("grain-start-more");
    rt.frame(0.016);
    assert!(!auditioning(&rt.state));
    assert!(rt.state.grain_panel.instrument.ready.is_none());

    // 5c. Retire on donor change.
    start_and_wait(&mut rt);
    assert!(auditioning(&rt.state));
    rt.click("grain-donor-next");
    rt.frame(0.016);
    assert!(!auditioning(&rt.state));
    assert!(rt.state.grain_panel.instrument.ready.is_none());

    // Still completely non-committing after all auditions and retirements.
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}
