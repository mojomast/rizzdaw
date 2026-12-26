//! Alternate MIDI take comparison. Every candidate, audition and Apply goes
//! through the controller's snapshot-checked workflow; the page never edits
//! the document until the explicit Apply.
use super::{Page, Palette, Studio};
use rizzdaw_rune::controller::MidiNote;
use rizzdaw_rune::controller::browser_preview::Audition;
use rizzdaw_rune::controller::takes::{TakeComparison, TakeVariant};
use rune::{El, el};
use std::sync::Arc;

#[derive(Default)]
pub struct State {
    comparison: Option<TakeComparison>,
    feedback: String,
    status: String,
    output: Audition,
    playing: bool,
    pending: Option<(TakeVariant, Arc<rizz_media::DecodedBuffer>)>,
    /// Last rendered alternate and frame count. The silent driver and focused
    /// tests still run the real offline render; source stays untouched.
    last_audition: Option<(TakeVariant, usize)>,
}

impl State {
    fn auditioning(&self) -> bool {
        self.playing || self.pending.is_some()
    }

    fn stop(&mut self) {
        self.pending = None;
        self.output.stop();
        self.playing = false;
    }

    fn reset(&mut self) {
        self.stop();
        self.comparison = None;
        self.feedback.clear();
        self.status.clear();
        self.last_audition = None;
    }
}

fn silent_output() -> bool {
    cfg!(test)
        || std::env::var_os("RIZZ_TEST_HEADLESS").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn current(s: &Studio) -> Option<&TakeComparison> {
    let comparison = s.takes.comparison.as_ref()?;
    let selected = s.selected()?;
    (selected.id() == comparison.source_id()
        && comparison.matches(s.song.doc(), s.song.ctl.document_revision()))
    .then_some(comparison)
}

pub fn stop(s: &mut Studio) {
    s.takes.stop();
}

pub(super) fn revoke_preview(s: &mut Studio) {
    if s.takes.auditioning() || s.takes.output.is_playing() {
        s.takes.stop();
        s.takes.status = "Audition stopped · source unchanged".into();
    }
}

pub fn poll(s: &mut Studio) -> bool {
    if s.takes.playing && current(s).is_none() {
        s.takes.stop();
        s.takes.status = "Audition stopped · source changed".into();
        return true;
    }
    s.takes.output.poll();
    if s.takes.playing && !s.takes.output.is_playing() {
        s.takes.playing = false;
        s.takes.status = "Audition finished · source unchanged".into();
        return true;
    }
    false
}

pub fn prepare(s: &mut Studio) {
    s.takes.reset();
    let Some(clip) = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .and_then(|track| track.clips().get(s.clip))
        .cloned()
    else {
        s.takes.feedback = "Select an editable MIDI clip to compare alternate takes".into();
        return;
    };
    match s.song.ctl.preview_alternate_takes(&clip) {
        Ok(comparison) => {
            s.takes.comparison = Some(comparison);
            s.takes.feedback =
                "Choose an alternate, audition it, then Apply. Nothing changes until Apply.".into();
        }
        Err(e) => s.takes.feedback = e.to_string(),
    }
}

pub fn open(s: &mut Studio) {
    s.switch(Page::TakeCompare);
    if s.page == Page::TakeCompare {
        prepare(s);
    }
}

fn choose(s: &mut Studio, variant: TakeVariant) {
    if s.page != Page::TakeCompare {
        return;
    }
    let result = match s.takes.comparison.as_mut() {
        Some(comparison) => comparison.choose(variant),
        None => return,
    };
    match result {
        Ok(()) => {
            let was_playing = s.takes.auditioning();
            s.takes.stop();
            s.takes.last_audition = None;
            s.takes.feedback.clear();
            s.takes.status = if was_playing {
                "Audition stopped · source unchanged".into()
            } else {
                format!("Selected {} · source unchanged", variant.label())
            };
        }
        Err(e) => s.takes.feedback = e.to_string(),
    }
}

fn audition(s: &mut Studio) {
    if s.page != Page::TakeCompare {
        return;
    }
    if s.takes.auditioning() {
        s.takes.stop();
        s.takes.status = "Audition stopped · source unchanged".into();
        return;
    }
    let Some(comparison) = s.takes.comparison.clone() else {
        return;
    };
    if !comparison.matches(s.song.doc(), s.song.ctl.document_revision())
        || s.selected()
            .is_none_or(|clip| clip.id() != comparison.source_id())
    {
        s.takes.feedback = "Source changed · compare the alternates again".into();
        return;
    }
    let Some(variant) = comparison.active() else {
        s.takes.feedback = "Choose an available alternate take first".into();
        return;
    };
    match s.song.ctl.audition_alternate_take(&comparison, variant) {
        Ok(buffer) => {
            let frames = buffer.frames();
            let label = variant.label();
            s.takes.last_audition = Some((variant, frames));
            if !crate::preview_allowed(s) || silent_output() {
                s.takes.playing = false;
                s.takes.status =
                    format!("Audition ready · {label} · {frames} frames · source unchanged");
                s.takes.feedback =
                    "Alternate rendered · source unchanged · Apply keeps the selection".into();
            } else {
                // Never open the independent stream from a UI action. Stop,
                // choosing another variant, and page changes cancel this intent.
                s.takes.pending = Some((variant, buffer));
                s.takes.status = "Audition pending · source unchanged".into();
                s.takes.feedback.clear();
            }
        }
        Err(e) => {
            s.takes.playing = false;
            s.takes.status.clear();
            s.takes.feedback = e.to_string();
        }
    }
}

pub(super) fn commit_preview(s: &mut Studio, allowed: bool) -> bool {
    if !allowed || silent_output() {
        let changed = s.takes.auditioning();
        revoke_preview(s);
        return changed;
    }
    let Some((variant, buffer)) = s.takes.pending.take() else {
        return false;
    };
    if s.page != Page::TakeCompare
        || s.prompt.is_some()
        || current(s).and_then(|comparison| comparison.active()) != Some(variant)
    {
        s.takes.stop();
        s.takes.status = "Audition cancelled · source unchanged".into();
        return true;
    }
    let frames = buffer.frames();
    let label = variant.label();
    match s.takes.output.play(buffer, false, 0.8, 0, frames) {
        Ok(()) => {
            s.takes.playing = true;
            s.takes.status = format!("Auditioning · {label} · {frames} frames · source unchanged");
            s.takes.feedback.clear();
        }
        Err(e) => {
            s.takes.playing = false;
            s.takes.status.clear();
            s.takes.feedback = format!("Audition output unavailable: {e}");
        }
    }
    true
}

fn apply(s: &mut Studio) {
    if s.page != Page::TakeCompare || s.prompt.is_some() {
        return;
    }
    let Some(comparison) = s.takes.comparison.clone() else {
        return;
    };
    let Some(variant) = comparison.active() else {
        s.takes.feedback = "Choose an available alternate take first".into();
        return;
    };
    if !comparison.matches(s.song.doc(), s.song.ctl.document_revision())
        || s.selected()
            .is_none_or(|clip| clip.id() != comparison.source_id())
    {
        s.takes.feedback = "Source changed · compare the alternates again".into();
        return;
    }
    let before = s.song.doc().clone();
    let depth = s.song.ctl.undo_stack().undo_len();
    s.run(|ctl| ctl.apply_alternate_take(&comparison));
    if s.notice.is_empty()
        && !Arc::ptr_eq(&before, s.song.doc())
        && s.song.ctl.undo_stack().undo_len() == depth.saturating_add(1)
    {
        s.takes.stop();
        s.takes.comparison = None;
        s.takes.last_audition = None;
        s.takes.status.clear();
        s.takes.feedback = format!("Applied {} · Ctrl+Z to undo", variant.label());
    } else if !s.notice.is_empty() {
        s.takes.feedback = s.notice.clone();
    } else {
        s.takes.feedback = "Nothing applied · source changed".into();
    }
}

fn describe_notes(notes: &[MidiNote]) -> String {
    let Some(first) = notes.first() else {
        return "No notes".into();
    };
    let (mut low, mut high, mut min_key, mut max_key) = (
        first.start,
        first.start + first.duration,
        first.key,
        first.key,
    );
    for note in notes.iter().skip(1) {
        low = low.min(note.start);
        high = high.max(note.start + note.duration);
        min_key = min_key.min(note.key);
        max_key = max_key.max(note.key);
    }
    format!(
        "{} notes · ticks {}–{} · MIDI {}–{}",
        notes.len(),
        low,
        high,
        min_key,
        max_key
    )
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let width = w / u;
    let height = h / u;
    let mut panel = el().key("takes-panel").size(w, h).fill(p.bg);
    panel = panel
        .child(
            p.label(
                "TAKE COMPARE    /    ALTERNATE MIDI TAKES",
                12.,
                700.,
                p.accent,
            )
            .absolute(24. * u, 16. * u),
        )
        .child(
            p.label(
                "Compare three takes from the selected MIDI clip. Audition never edits; Apply is one undo step.",
                13.,
                500.,
                p.dim,
            )
            .absolute(24. * u, 38. * u),
        );
    let source = match (s.song.doc().tracks().get(s.track), s.selected()) {
        (Some(track), Some(clip)) => match crate::Controller::editable_midi_grid(track, clip) {
            Ok(grid) => format!(
                "Source  ·  {} / {}  ·  {} notes  ·  {} bars",
                track.name(),
                clip.name(),
                grid.notes.len(),
                grid.bars
            ),
            Err(reason) => format!("Select an editable MIDI clip  ·  {reason}"),
        },
        _ => "Select an editable MIDI clip in Arrange or MIDI notes.".into(),
    };
    let state = &s.takes;
    let text_width = (width - 48.).max(120.);
    panel = panel
        .child(
            p.label(source, 14., 650., p.ink)
                .key("takes-source")
                .size(text_width * u, 20. * u)
                .truncate()
                .absolute(24. * u, 66. * u),
        )
        .child(
            p.control(
                "takes-prepare",
                if state.comparison.is_some() {
                    "Refresh alternates"
                } else {
                    "Compare alternates"
                },
                154.,
                false,
                prepare,
            )
            .absolute(24. * u, 92. * u),
        )
        .child(
            p.label(&state.feedback, 12., 600., p.accent)
                .key("takes-feedback")
                .size(text_width * u, 18. * u)
                .truncate()
                .absolute(24. * u, 126. * u),
        )
        .child(
            p.label(&state.status, 12., 550., p.dim)
                .key("takes-status")
                .size(text_width * u, 18. * u)
                .truncate()
                .absolute(24. * u, 146. * u),
        )
        .child(
            p.label(
                state
                    .last_audition
                    .map(|(variant, frames)| {
                        format!(
                            "Last audition  ·  {}  ·  {frames} frames  ·  source unchanged",
                            variant.label()
                        )
                    })
                    .unwrap_or_default(),
                12.,
                500.,
                p.dim,
            )
            .key("takes-last-audition")
            .size(text_width * u, 18. * u)
            .truncate()
            .absolute(24. * u, 164. * u),
        );
    if let Some(comparison) = current(s) {
        let labels = comparison.labels();
        for (index, variant) in TakeVariant::ALL.into_iter().enumerate() {
            let y = 194. + index as f32 * 66.;
            let available = comparison.notes(variant).is_some();
            let detail = match comparison.notes(variant) {
                Some(notes) => describe_notes(notes),
                None => format!(
                    "Unavailable · {}",
                    comparison.reason(variant).unwrap_or("not distinct")
                ),
            };
            panel = panel
                .child(
                    p.control(
                        &format!("takes-choice-{index}"),
                        labels[index],
                        300.,
                        comparison.active() == Some(variant),
                        move |s| choose(s, variant),
                    )
                    .disabled(!available)
                    .absolute(24. * u, y * u),
                )
                .child(
                    p.label(detail, 12., 500., p.dim)
                        .key(format!("takes-choice-{index}-summary"))
                        .size(text_width * u, 18. * u)
                        .truncate()
                        .absolute(34. * u, (y + 32.) * u),
                );
        }
    } else if s.takes.comparison.is_some() {
        panel = panel.child(
            p.label(
                "Source changed · Compare alternates again",
                16.,
                650.,
                p.accent,
            )
            .key("takes-stale")
            .absolute(24. * u, 200. * u),
        );
    } else {
        panel = panel.child(
            p.label(
                "Choose Compare alternates to derive three takes from the selected clip.",
                14.,
                500.,
                p.dim,
            )
            .key("takes-hint")
            .absolute(24. * u, 200. * u),
        );
    }
    if s.takes.comparison.is_some() {
        let bottom = (height - 58.).max(220.);
        panel = panel
            .child(
                p.control(
                    "takes-audition",
                    if s.takes.auditioning() {
                        "Stop audition"
                    } else {
                        "Audition"
                    },
                    142.,
                    s.takes.auditioning(),
                    audition,
                )
                .absolute(24. * u, bottom * u),
            )
            .child(
                p.control("takes-apply", "Apply", 132., true, apply)
                    .absolute((width - 156.).max(24.) * u, bottom * u),
            );
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::ClipId;
    use rizzdaw_rune::controller::Controller;
    use rune::{Env, Runtime};

    fn project() -> anyhow::Result<(rizzdaw_cli::Staging, std::path::PathBuf)> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let seed = Controller::create(&dir.path().join("Seed.rizz"))?;
        let mut ctl = Controller::open(seed, true)?;
        let track = ctl.project().tracks()[0].id();
        let id: ClipId = ctl.append_midi_bars(track, 1)?;
        for (start, key, velocity) in [(0, 60, 96), (0, 64, 88), (480, 67, 100), (960, 72, 92)] {
            let clip = ctl
                .project()
                .track(track)
                .unwrap()
                .clip(id)
                .unwrap()
                .clone();
            ctl.add_note(&clip, start, key, velocity)?;
        }
        let song = dir.path().join("Takes.rizz");
        ctl.save_as(&song)?;
        drop(ctl);
        Ok((dir, song))
    }

    fn runtime() -> anyhow::Result<(rizzdaw_cli::Staging, Runtime<Studio>)> {
        let (dir, path) = project()?;
        let song = crate::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            crate::view,
            (1280., 720.),
            Env::new(true, 1.),
        );
        rt.frame(0.0);
        rt.update(|s, _| {
            s.select_clip(0, 0);
            open(s);
        });
        rt.frame(0.016);
        Ok((dir, rt))
    }

    #[test]
    fn global_stop_cancels_pending_and_active_take_auditions_on_press() -> anyhow::Result<()> {
        let (_dir, mut rt) = runtime()?;
        let before = rt.state.song.doc().clone();
        let revision = rt.state.song.ctl.document_revision();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("takes-choice-1");
        rt.frame(0.016);
        let variant = TakeVariant::Octave;
        let comparison = current(&rt.state).expect("current comparison");
        assert_eq!(comparison.active(), Some(variant));
        let buffer = rt
            .state
            .song
            .ctl
            .audition_alternate_take(comparison, variant)?;
        assert!(buffer.frames() > 0);

        for menu in [false, true] {
            for active in [false, true] {
                // The silent driver never opens a device. Stage the two ownership
                // states separately and check cancellation before the next poll.
                if active {
                    rt.state.takes.playing = true;
                } else {
                    rt.state.takes.pending = Some((variant, buffer.clone()));
                }
                let (x, y) = rt.find("stop").expect("header Stop");
                if menu {
                    rt.click("menu-file");
                    rt.frame(0.016);
                    assert!(rt.state.menus.is_open());
                }
                assert!(rt.state.takes.auditioning());
                rt.pointer_down(x, y);
                rt.frame(0.016);
                assert!(!rt.state.menus.is_open());
                assert!(!rt.state.takes.auditioning());
                assert_eq!(rt.state.takes.status, "Audition stopped · source unchanged");
                rt.pointer_up(x, y);
                rt.frame(0.016);
                assert!(!rt.state.takes.auditioning());
                assert_eq!(current(&rt.state).and_then(|c| c.active()), Some(variant));
            }
        }
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn undo_in_take_compare_retires_active_audition_without_rearming() -> anyhow::Result<()> {
        let (_dir, mut rt) = runtime()?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.state.song.ctl.set_tempo(118.)?;
        prepare(&mut rt.state);
        choose(&mut rt.state, TakeVariant::Octave);
        rt.frame(0.016);
        assert!(current(&rt.state).is_some());
        // Stage active ownership without opening an output device. A stale
        // source must cancel the audition, not report normal completion.
        rt.state.takes.playing = true;
        rt.click("menu-edit");
        rt.frame(0.016);
        rt.click("edit-undo");
        rt.frame(0.016);
        assert!(rt.state.page == Page::TakeCompare && current(&rt.state).is_none());
        assert!(poll(&mut rt.state));
        assert!(!rt.state.takes.auditioning());
        assert_eq!(rt.state.takes.status, "Audition stopped · source changed");
        assert!(!poll(&mut rt.state));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(rt.state.song.ctl.undo_stack().can_redo());
        Ok(())
    }

    #[test]
    fn runtime_auditions_three_choices_and_applies_one_undo_step() -> anyhow::Result<()> {
        let (_dir, mut rt) = runtime()?;
        assert!(rt.state.page == Page::TakeCompare);
        assert!(rt.find("takes-panel").is_some());
        for index in 0..3 {
            assert!(
                rt.find(&format!("takes-choice-{index}")).is_some(),
                "missing take choice {index}"
            );
        }
        assert!(rt.find("takes-audition").is_some());
        assert!(rt.find("takes-apply").is_some());

        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let original = Controller::midi_grid(&rt.state.song.doc().tracks()[0].clips()[0])?.notes;

        rt.click("takes-choice-1");
        rt.frame(0.016);
        let comparison = rt
            .state
            .takes
            .comparison
            .as_ref()
            .expect("prepared comparison");
        assert_eq!(comparison.active(), Some(TakeVariant::Octave));
        let chosen = comparison
            .notes(TakeVariant::Octave)
            .expect("octave alternate")
            .to_vec();
        assert_ne!(chosen, original);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        // Audition renders the real alternate but leaves source and history
        // untouched, even on the silent driver used by focused tests.
        rt.click("takes-audition");
        rt.frame(0.016);
        let (variant, frames) = rt.state.takes.last_audition.expect("audition rendered");
        assert_eq!(variant, TakeVariant::Octave);
        assert!(frames > 0);
        assert!(rt.state.takes.status.contains("source unchanged"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(!rt.state.song.ctl.undo_stack().is_dirty());
        assert_eq!(
            Controller::midi_grid(&rt.state.song.doc().tracks()[0].clips()[0])?.notes,
            original
        );

        // Explicit Apply publishes exactly the reviewed alternate in one undo
        // step; the stale comparison is retired.
        rt.click("takes-apply");
        rt.frame(0.016);
        assert!(rt.state.takes.feedback.contains("Applied"));
        assert!(rt.state.takes.comparison.is_none());
        let applied_doc = rt.state.song.doc().clone();
        assert!(!Arc::ptr_eq(&before, &applied_doc));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert_eq!(
            Controller::midi_grid(&applied_doc.tracks()[0].clips()[0])?.notes,
            chosen
        );

        rt.update(|s, _| s.undo());
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.update(|s, _| s.redo());
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&applied_doc, rt.state.song.doc()));
        assert_eq!(
            Controller::midi_grid(&rt.state.song.doc().tracks()[0].clips()[0])?.notes,
            chosen
        );
        Ok(())
    }

    #[test]
    fn runtime_trim_invalidates_stale_choice_without_applying() -> anyhow::Result<()> {
        let (_dir, mut rt) = runtime()?;
        rt.click("takes-choice-1");
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .takes
                .comparison
                .as_ref()
                .and_then(|comparison| comparison.active()),
            Some(TakeVariant::Octave)
        );
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let clip_id = rt.state.selected().expect("selected take source").id();

        rt.update(move |s, _| {
            s.song
                .ctl
                .trim_clip(clip_id, rizz_core::edit::TrimEdge::End, -240)
                .expect("trim take source");
        });
        rt.frame(0.016);
        assert!(rt.find("takes-stale").is_some());
        assert_eq!(
            rt.state
                .takes
                .comparison
                .as_ref()
                .and_then(|comparison| comparison.active()),
            Some(TakeVariant::Octave),
            "the stale choice remains visible for diagnosis but must not apply"
        );
        let trimmed = rt.state.song.doc().clone();
        let trimmed_depth = rt.state.song.ctl.undo_stack().undo_len();
        assert!(!Arc::ptr_eq(&before, &trimmed));
        assert_eq!(trimmed_depth, depth + 1);

        rt.click("takes-audition");
        rt.frame(0.016);
        assert!(rt.state.takes.feedback.contains("changed"));
        assert!(rt.state.takes.last_audition.is_none());
        rt.click("takes-apply");
        rt.frame(0.016);
        assert!(rt.state.takes.feedback.contains("changed"));
        assert!(Arc::ptr_eq(&trimmed, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), trimmed_depth);
        assert_eq!(
            rt.state.selected().expect("trimmed selection").id(),
            clip_id,
            "trim preserves the musician's selected clip identity"
        );
        assert!(rt.state.takes.comparison.is_some());
        Ok(())
    }

    #[test]
    fn runtime_refuses_stale_source_without_changing_history() -> anyhow::Result<()> {
        let (_dir, mut rt) = runtime()?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        // Change the source after the comparison was built.
        rt.update(|s, _| {
            s.song.ctl.set_tempo(118.).expect("tempo edit");
        });
        rt.frame(0.016);
        assert!(rt.find("takes-stale").is_some());
        let edited = rt.state.song.doc().clone();
        let edited_depth = rt.state.song.ctl.undo_stack().undo_len();
        assert_eq!(edited_depth, depth + 1);

        rt.click("takes-audition");
        rt.frame(0.016);
        assert!(rt.state.takes.feedback.contains("changed"));
        assert!(rt.state.takes.last_audition.is_none());
        rt.click("takes-apply");
        rt.frame(0.016);
        assert!(rt.state.takes.feedback.contains("changed"));
        assert!(Arc::ptr_eq(&edited, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), edited_depth);
        assert!(rt.state.takes.comparison.is_some());
        assert!(!Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }
}
