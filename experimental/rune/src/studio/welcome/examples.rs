//! A short listening guide, not an inventory of installed projects. Only the
//! chosen filename in the musician's folder is considered. The reference
//! never goes through a Studio session transition, even on failure.
use super::{
    Palette, Studio, Transition, examples_dir, request_open,
    review::{action, guard},
};
use crate::Controller;
use anyhow::{Context, Result, ensure};
use rizz_core::ProjectId;
use rizz_persist::paths::canonical_path;
use rune::{El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, text_input};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, Weak},
    thread::JoinHandle,
};

struct Study {
    key: &'static str,
    name: &'static str,
    cue: &'static str,
    folder: &'static str,
    file: &'static str,
}

const STUDIES: &[Study] = &[
    Study {
        key: "study-tidemarks",
        name: "Tidemarks",
        cue: "96 BPM · Follow the four-note question through the half-time break at bar 21.",
        folder: "agent-tidemarks",
        file: "Tidemarks.rizz",
    },
    Study {
        key: "study-northbound",
        name: "Northbound Static",
        cue: "124 BPM · Compare the lead in Chorus A (bar 9) and Chorus B (bar 21).",
        folder: "agent-northbound",
        file: "Northbound Static.rizz",
    },
    Study {
        key: "study-lantern",
        name: "Low Lantern",
        cue: "100 BPM · Hear six voices share a reverb. Try changing the reprise at bar 10.",
        folder: "agent-ensemble",
        file: "Low Lantern.rizz",
    },
    Study {
        key: "study-duet",
        name: "Forge · Low-end duet",
        cue: "108 BPM · Compare short electric bass pickups with long sub notes.",
        folder: "forge-performance",
        file: "fw289-low-end-duet.rizz",
    },
    Study {
        key: "study-gravity",
        name: "Gravity",
        cue: "144 BPM · Loop bars 9–16 and listen to the bass bends without the kick.",
        folder: "showcase/gravity",
        file: "Gravity.rizz.json",
    },
    Study {
        key: "study-silt",
        name: "Silt Radio · Full mix",
        cue: "84 BPM · Jump to bar 13 to hear the hook turn upside down.",
        folder: "factory/sessions/Silt Radio",
        file: "Silt Radio - Full Mix.rizz.json",
    },
];

struct WorkingCopy {
    source: PathBuf,
    parent: PathBuf,
    path: PathBuf,
    generation: blake3::Hash,
}

fn folder(path: &Path) -> Result<()> {
    let invalid = "Enter a full local folder path without links or parent steps.";
    ensure!(
        path.is_absolute() && !path.to_string_lossy().starts_with("//"),
        invalid
    );
    #[cfg(windows)]
    ensure!(
        matches!(path.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::Disk(_))),
        invalid
    );
    let mut current = PathBuf::new();
    for part in path.components() {
        current.push(part);
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        ensure!(!matches!(part, Component::ParentDir), invalid);
        let meta = fs::symlink_metadata(&current).context("Choose an existing folder")?;
        ensure!(meta.is_dir() && guard::plain(&meta), invalid);
    }
    ensure!(canonical_path(path)? == path, invalid);
    Ok(())
}

fn collect(
    study: &Study,
    source: PathBuf,
    parent: PathBuf,
    alive: Weak<()>,
) -> Result<WorkingCopy> {
    folder(&source).context("Check the reference folder")?;
    folder(&parent).context("Check the destination folder")?;
    ensure!(
        !parent.starts_with(&source),
        "Choose a destination outside the reference folder."
    );
    let path = source.join(study.file);
    let (bytes, _) =
        guard::project(&path).with_context(|| format!("Cannot read {}", study.file))?;
    ensure!(
        rizz_persist::container::has_magic(&bytes) == study.file.ends_with(".rizz"),
        "Wrong project format for {}",
        study.file
    );
    // Require the complete local media set before the controller can consider
    // absolute fallback paths. The normal loader then validates Forge and DSP.
    let doc = rizz_persist::project::decode_any(&bytes, &rizz_persist::NoCodec)?.document;
    ensure!(
        (1..=4096).contains(&doc.media().len()),
        "Expected a study with backing audio."
    );
    let mut budget = 512 << 20;
    for media in doc.media().values() {
        ensure!(
            matches!(
                guard::audio(
                    &source,
                    media.path_relative(),
                    media.content_hash().as_str(),
                    &mut budget,
                    &alive
                )?,
                guard::Link::Verified
            ),
            "Missing, changed or unsafe audio. Keep all backing files with the project."
        );
    }
    ensure!(alive.strong_count() != 0, "Study closed");
    let reference = Controller::open_reviewed(&path, true, blake3::hash(&bytes))?;
    ensure!(alive.strong_count() != 0, "Study closed");
    let path = reference.collect_copy(&parent)?;
    let generation = blake3::hash(&guard::project(&path)?.0);
    Ok(WorkingCopy {
        source,
        parent,
        path,
        generation,
    })
}

struct Job {
    key: &'static str,
    worker: JoinHandle<Result<WorkingCopy>>,
}

pub(super) struct Browser {
    session: ProjectId,
    revision: u64,
    visible: bool,
    study: Option<&'static Study>,
    folders: [TextEdit; 2],
    job: Option<Job>,
    alive: Arc<()>,
    // Only successful Collect results, at most one per study. Back and failed
    // retries never replace a receipt with a guess about a destination.
    receipts: BTreeMap<&'static str, WorkingCopy>,
    changing_folders: bool,
    error: String,
}

impl Browser {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn offered(&self) -> Option<&WorkingCopy> {
        if self.busy() || self.changing_folders {
            return None;
        }
        self.receipts.get(self.study?.key)
    }

    fn current(&self, session: ProjectId, revision: u64) -> bool {
        self.session == session && self.revision == revision
    }
}

pub(super) fn poll(s: &mut Studio) -> bool {
    let Some(w) = s.welcome.as_mut() else {
        return false;
    };
    let Some(browser) = w.examples.as_mut() else {
        return false;
    };
    if !browser.current(s.session_id, s.song.ctl.document_revision()) {
        w.examples = None;
        s.notice = "Session changed · choose the example again.".into();
        return true;
    }
    let Some(job) = browser.job.take_if(|job| job.worker.is_finished()) else {
        return false;
    };
    let selected = browser.study.is_some_and(|study| study.key == job.key);
    match job.worker.join() {
        Ok(Ok(copy)) => {
            browser.receipts.insert(job.key, copy);
            if selected {
                browser.changing_folders = false;
            }
        }
        _ if !selected => {}
        Ok(Err(e)) => browser.error = format!("Cannot collect: {e:#}"),
        Err(_) => browser.error = "Copy interrupted. Check the destination before retrying.".into(),
    }
    true
}

fn active(s: &mut Studio) -> Option<&mut Browser> {
    let w = s.welcome.as_mut()?;
    if s.prompt.is_some() || s.project_path.active() || !w.can_find() {
        return None;
    }
    w.examples
        .as_mut()
        .filter(|b| b.visible && b.current(s.session_id, s.song.ctl.document_revision()))
}

fn start(s: &mut Studio, tx: &mut Tx) {
    let Some(b) = active(s) else { return };
    let Some(study) = b.study else { return };
    if b.busy() || b.offered().is_some() {
        return;
    }
    let [source, parent] = b.folders.each_ref().map(|edit| PathBuf::from(&edit.text));
    let alive = Arc::downgrade(&b.alive);
    b.error.clear();
    match std::thread::Builder::new()
        .name("welcome-example".into())
        .spawn(move || collect(study, source, parent, alive))
    {
        Ok(worker) => {
            b.job = Some(Job {
                key: study.key,
                worker,
            });
            tx.focus("study-back", true);
        }
        Err(e) => b.error = format!("Could not start the copy: {e}"),
    }
}

fn open(s: &mut Studio, tx: &mut Tx, path: &Path, generation: blake3::Hash) {
    if let Some(copy) = active(s).and_then(|b| b.offered())
        && copy.path == path
        && copy.generation == generation
    {
        let transition = Transition::Reviewed(copy.path.clone(), copy.generation);
        request_open(s, tx, transition);
    }
}

fn change_folders(s: &mut Studio, tx: &mut Tx) {
    let Some(b) = active(s) else { return };
    let Some(copy) = b.offered() else { return };
    b.folders = [&copy.source, &copy.parent].map(|folder| {
        let text = folder.to_str().unwrap_or_default();
        let mut edit = TextEdit::new(text);
        edit.set_selection(0, text.len());
        edit
    });
    b.changing_folders = true;
    tx.focus("study-destination", true);
    tx.instant();
}

fn back(s: &mut Studio, tx: &mut Tx) {
    let Some(b) = active(s) else { return };
    if let Some(study) = b.study.take() {
        // Cancel preflight, but keep the worker slot until even a Collect
        // already past cancellation has returned its own study's receipt.
        b.alive = Arc::new(());
        b.changing_folders = false;
        b.error.clear();
        tx.focus(if b.busy() { "study-back" } else { study.key }, true);
    } else {
        b.visible = false;
        tx.focus("welcome-examples", true);
    }
    tx.instant();
}

fn show(s: &mut Studio, tx: &mut Tx) {
    let Some(w) = &mut s.welcome else { return };
    if !w.can_find() || s.prompt.is_some() || s.project_path.active() {
        return;
    }
    let browser = w.examples.get_or_insert_with(|| Browser {
        session: s.session_id,
        revision: s.song.ctl.document_revision(),
        visible: false,
        study: None,
        folders: [TextEdit::new(""), TextEdit::new("")],
        job: None,
        alive: Arc::new(()),
        receipts: BTreeMap::new(),
        changing_folders: false,
        error: String::new(),
    });
    if browser.visible || !browser.current(s.session_id, s.song.ctl.document_revision()) {
        return;
    }
    browser.visible = true;
    tx.focus(
        if browser.busy() {
            "study-back"
        } else {
            STUDIES[0].key
        },
        true,
    );
    tx.instant();
}

pub(super) fn button(s: &Studio, p: &Palette) -> El {
    let u = p.scale;
    action(p, "welcome-examples", "More examples…", 132., false, show)
        .size(132. * u, 24. * u)
        .label("More examples · make an editable copy of a local project")
        .help("Tidemarks, Northbound Static, Low Lantern and more. Requires local files. Available after the recovery check.")
        .disabled(!s.welcome.as_ref().is_some_and(super::State::can_find))
}

fn choose(s: &mut Studio, tx: &mut Tx, study: &'static Study) {
    let Some(b) = active(s) else { return };
    if b.study.is_some() || b.busy() {
        return;
    }
    b.study = Some(study);
    if b.offered().is_some() {
        tx.focus("study-open", true);
        tx.instant();
        return;
    }
    // Only suggest a checked-in JSON demo when that exact file exists.
    // Generated masters live wherever the user ran the offline recipe.
    let hint = study
        .file
        .ends_with(".json")
        .then(|| examples_dir().join(study.folder))
        .filter(|dir| dir.join(study.file).is_file())
        .and_then(|dir| canonical_path(&dir).ok());
    let text = hint.as_deref().and_then(Path::to_str).unwrap_or_default();
    b.folders[0] = TextEdit::new(text);
    b.folders[0].set_selection(0, text.len());
    tx.focus("study-source", true);
    tx.instant();
}

pub(super) fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> Option<El> {
    let b = s.welcome.as_ref()?.examples.as_ref()?;
    if !b.visible || s.prompt.is_some() || s.project_path.active() {
        return None;
    }
    let u = p.scale;
    let width = (w - 24. * u).min(600. * u);
    let height = (h - 24. * u).min(396. * u);
    let inner = width - 32. * u;
    let title = b.study.map_or("Local examples", |study| study.name);
    let mut body = col()
        .key(if b.study.is_some() {
            "study-detail"
        } else {
            "study-list"
        })
        .size(inner, height - 60. * u)
        .gap(8. * u)
        .scroll(ScrollSpec::default());
    let line = |text: &str| p.label(text, 13., 500., p.ink).w(inner - 8. * u).wrap();
    if let Some(study) = b.study {
        body = body.child(line(study.cue));
        if let Some(copy) = b.offered() {
            let target = copy.path.clone();
            let generation = copy.generation;
            let path = copy.path.display();
            body = body
                .child(line(
                    "Collected this session. Open copy checks the saved version again.",
                ))
                .child(line(&path.to_string()).role("status"))
                .child(
                    action(p, "study-open", "Open copy", 132., true, move |s, tx| {
                        open(s, tx, &target, generation)
                    })
                    .autofocus()
                    .label(format!("Open editable copy · {path}")),
                )
                .child(
                    action(
                        p,
                        "study-folders",
                        "Change folders…",
                        156.,
                        false,
                        change_folders,
                    )
                    .help("Choose a different reference or destination to collect another copy."),
                )
                .child(line(&s.notice));
        } else if b.busy() {
            body = body.child(line("Checking the project and collecting media… Back stops waiting. A copy already in progress may finish on disk.").role("status"));
        } else {
            let guide = if study.file.ends_with(".rizz") {
                format!(
                    "Keep the finished project with its Forge-* folders. For offline preparation see examples/{}/README.md.",
                    study.folder
                )
            } else {
                format!(
                    "Keep the WAVs with the project. Source: examples/{}/",
                    study.folder
                )
            };
            body = body.child(line(&guide));
            for (i, (key, label)) in [
                (
                    "study-source",
                    format!("Full path to the folder containing {}", study.file),
                ),
                (
                    "study-destination",
                    "Existing parent folder for your new copy".to_string(),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                body = body.child(line(&label));
                let field = text_input(&b.folders[i], TextStyle::new(14. * u, 500.))
                    .key(key)
                    .label(label)
                    .single_line()
                    .size(inner - 8. * u, 32. * u)
                    .padding(6. * u)
                    .fill(p.bg)
                    .color(p.ink)
                    .border(1., p.dim)
                    .focus_ring(2., 1., p.accent)
                    .on_edit_opt(move |s: &mut Studio| active(s).map(|b| &mut b.folders[i]));
                body = body.child(if i == 0 { field.autofocus() } else { field });
            }
            body = body.child(action(p, "study-collect", "Collect copy", 132., true, start)
                .help("Enter full local folder paths. Copies the project and its audio to a new subfolder without replacing an existing copy."));
            if !b.error.is_empty() {
                body = body.child(line(&b.error).key("study-error").role("status"));
            }
        }
    } else {
        body = body.child(if b.busy() {
            line("Waiting for the previous copy to finish before choosing another study…").role("status")
        } else {
            line("Bring your own local files. Choose a study to see what you need and make an editable copy.")
        });
        for study in STUDIES {
            let button = action(
                p,
                study.key,
                study.name,
                inner / u - 8.,
                false,
                move |s, tx| choose(s, tx, study),
            )
            .label(format!(
                "{} · requires local {} · {}",
                study.name, study.file, study.cue
            ))
            .help(study.cue)
            .disabled(b.busy());
            body = body.child(if !b.busy() && study.key == STUDIES[0].key {
                button.autofocus()
            } else {
                button
            });
        }
    }
    let dialog = el()
        .key("welcome-studies")
        .role("dialog")
        .label(title)
        .modal_tx(false, back)
        .size(width, height)
        .radius(8. * u)
        .fill(p.panel)
        .border(1., p.accent)
        .child(
            p.label(title, 16., 650., p.accent)
                .size(inner - 80. * u, 22. * u)
                .truncate()
                .absolute(16. * u, 12. * u),
        )
        .child(action(p, "study-back", "Back", 72., false, back).absolute(width - 88. * u, 8. * u))
        .child(body.absolute(16. * u, 46. * u));
    Some(
        el().size(w, h)
            .absolute(0., 0.)
            .fill(p.bg.alpha(0.72))
            .child(dialog.absolute((w - width) / 2., (h - height) / 2.)),
    )
}
