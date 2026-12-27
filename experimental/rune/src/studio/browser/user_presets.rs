//! User sounds are read on a worker, then applied from the checked snapshot.
//! A path is never a replacement instruction: the musician chooses a row and
//! a target explicitly. No writes to the originating bank.
use super::{Palette, Studio, stop_preview};
use rizz_engine::forge_live::RecipeStateClass;
use rizzdaw_rune::controller::forge::user_bank::{UserBank, UserPreset};
use rune::{El, FileDialogOptions, TextEdit, TextStyle, Tx, col, row, text_input};
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{Arc, Weak, mpsc},
};

#[path = "user_presets/compare.rs"]
mod compare;
use compare::{PresetDiff, compare_presets};

struct Sound {
    preset: UserPreset,
    search: String,
}

struct Bank {
    sounds: Vec<Sound>,
    issues: Vec<String>,
}

/// Saved-preset comparison state. The captured bank snapshot is validated by
/// pointer before rendering or applying so a replaced import can never be
/// mistaken for the presets the musician chose. Nothing here is applied until
/// the explicit Apply action runs through the ordinary host path.
struct Compare {
    bank: Arc<Bank>,
    a: Option<usize>,
    b: Option<usize>,
    showing: bool,
    diff: Option<Result<PresetDiff, String>>,
}

#[derive(Clone, Copy)]
enum Side {
    A,
    B,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    from_sounds: bool,
    // First assignment inspects every MIDI clip. Cache only the immutable source.
    midi_source: RefCell<Option<(Weak<rizz_core::Track>, bool)>>,
    path: TextEdit,
    search: TextEdit,
    favourites: bool,
    page: usize,
    status: String,
    choosing: bool,
    scan: Option<mpsc::Receiver<Result<UserBank, String>>>,
    issue: usize,
    bank: Option<Arc<Bank>>,
    compare: Option<Compare>,
}

impl State {
    pub(super) fn busy(&self) -> bool {
        self.scan.is_some()
    }
}

pub(super) fn open(s: &mut Studio, tx: &mut Tx) {
    super::import::dismiss(s);
    stop_preview(s);
    let state = &mut s.browser.user_presets;
    state.open = true;
    state.from_sounds = false;
    state.compare = None;
    let focus = if state.busy() || state.choosing {
        "user-preset-back"
    } else if state
        .bank
        .as_ref()
        .is_some_and(|bank| !bank.sounds.is_empty())
    {
        "user-preset-search"
    } else {
        "user-preset-path"
    };
    tx.focus_when_shown(focus, true);
    tx.instant();
}

pub(super) fn open_from_sounds(s: &mut Studio, tx: &mut Tx) {
    // Browsing and comparison are useful even without an eligible destination.
    if busy_edit(s) || s.song.ctl.browser_import_active() {
        s.notice = "Finish the active take, edit or import before leaving Sounds".into();
        return;
    }
    s.switch(crate::Page::Browser);
    if s.page == crate::Page::Browser {
        open(s, tx);
        s.browser.user_presets.from_sounds = true;
    }
}

fn back(s: &mut Studio, tx: &mut Tx) {
    if !s.browser.user_presets.open || s.browser.user_presets.compare.is_some() || tx.key_repeat() {
        return;
    }
    if s.browser.user_presets.from_sounds && s.page == crate::Page::Browser {
        if busy_edit(s) {
            s.notice = "Finish the active take or edit before returning to Sounds".into();
            return;
        }
        if s.layout.float_editor {
            s.notice = "Dock the editor to return to Sounds".into();
            return;
        }
        s.switch(crate::Page::Arrange);
        crate::timeline_tools::show(s, crate::timeline_tools::Tool::Sounds);
        if crate::timeline_tools::sounds_visible(s) {
            tx.focus_when_shown("sounds-user-bank", true);
        }
    } else {
        tx.focus_when_shown("browser-user-bank", true);
    }
    s.browser.user_presets.open = false;
    tx.instant();
}

fn load(s: &mut Studio, folder: PathBuf) {
    let state = &mut s.browser.user_presets;
    if !state.open || state.busy() || state.choosing {
        return;
    }
    state.bank = None;
    state.compare = None;
    state.page = 0;
    state.favourites = false;
    state.search = TextEdit::default();
    if !folder.is_absolute() {
        state.status = "Enter the full path of a preset folder".into();
        return;
    }
    match UserBank::scan(folder) {
        Ok(job) => {
            state.scan = Some(job);
            state.status = "Reading user presets…".into();
        }
        Err(e) => state.status = format!("Cannot start preset import: {e}"),
    }
}

fn load_path(s: &mut Studio) {
    let path = PathBuf::from(&s.browser.user_presets.path.text);
    load(s, path);
}

fn browse(s: &mut Studio, tx: &mut Tx) {
    let session = s.session_id;
    let state = &mut s.browser.user_presets;
    if state.choosing || state.busy() {
        return;
    }
    state.choosing = true;
    tx.open_folder(
        FileDialogOptions {
            title: "Choose a Forge preset folder".into(),
            ..Default::default()
        },
        move |s: &mut Studio, result, tx| {
            if session != s.session_id {
                return;
            }
            let state = &mut s.browser.user_presets;
            state.choosing = false;
            if !state.open {
                return;
            }
            match result {
                Ok(Some(path)) => {
                    // Keep native spelling through the scan; never use lossy
                    // display text to reconstitute an OS-provided path.
                    state.path = TextEdit::new(path.to_str().unwrap_or_default());
                    load(s, path);
                }
                Ok(None) => (),
                Err(e) => {
                    state.status = format!("Enter a folder path and choose Import · {e}");
                    tx.focus("user-preset-path", false);
                }
            }
        },
    );
}

pub(super) fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let state = &mut s.browser.user_presets;
    let Some(job) = state.scan.as_ref() else {
        return false;
    };
    match job.try_recv() {
        Err(mpsc::TryRecvError::Empty) => {
            tx.wake_after(std::time::Duration::from_millis(60));
            return false;
        }
        Ok(Ok(bank)) => {
            let sounds: Vec<_> = bank
                .presets()
                .iter()
                .map(|preset| Sound {
                    search: format!(
                        "{} {}",
                        preset.name(),
                        preset
                            .path()
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                    )
                    .to_lowercase(),
                    preset: preset.clone(),
                })
                .collect();
            state.issue = 0;
            state.status = if let Some(issue) = bank.issues().first() {
                format!(
                    "{} loaded · skipped 1/{}: {issue}",
                    sounds.len(),
                    bank.issues().len()
                )
            } else if sounds.is_empty() {
                "No .json files found · choose a folder of portable Forge sessions or v1 patches"
                    .into()
            } else {
                format!(
                    "{} presets ready · Apply embeds the sound with your MIDI",
                    sounds.len()
                )
            };
            state.bank = Some(Arc::new(Bank {
                sounds,
                issues: bank.issues().to_vec(),
            }));
            state.compare = None;
        }
        Ok(Err(e)) => state.status = format!("Import failed: {e:#}"),
        Err(_) => state.status = "Preset reader stopped · try another folder".into(),
    }
    state.scan = None;
    true
}

const NO_TARGET: &str = "Select an editable MIDI phrase or live Forge track";
const BUSY_DRAFT: &str = "Finish the active take or edit before loading a sound";

fn busy_edit(s: &Studio) -> bool {
    s.prompt.is_some()
        || crate::forge::pending(s)
        || s.song.ctl.undo_stack().in_gesture()
        || s.record.active()
        || s.performance_take.active()
        || s.midiin.active()
        || s.automation.active()
}

/// Ordinary Apply is deliberately blocked while an edit, gesture, record take
/// or automation interaction is active, and while a Forge draft/editor session
/// has unapplied work. Saved-preset comparison is read-only; Apply from the
/// comparison reuses the exact same gate and host Apply path.
fn apply_block_reason(s: &Studio, target: Option<rizz_core::TrackId>) -> Option<&'static str> {
    let Some(track) = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .filter(|t| Some(t.id()) == target)
    else {
        return Some(NO_TARGET);
    };
    let ctl = &s.song.ctl;
    if busy_edit(s)
        || crate::forge::editing(s)
        || ctl.plugin_changes_pending()
        || ctl.browser_import_active()
    {
        return Some(BUSY_DRAFT);
    }
    if s.lost {
        return Some("Restore audio before applying a preset");
    }
    if ctl.extensions().newer_schema.is_some() {
        return Some("Newer project is read-only");
    }
    if ctl.track_locked(track.id()).unwrap_or(true) || rizz_engine::freeze::is_frozen(track) {
        return Some("Unlock or unfreeze the selected track first");
    }
    if let Some(slot) = track.native_instrument() {
        if !rizzdaw_rune::controller::forge::live_midi(track) {
            return Some(NO_TARGET);
        }
        return (!slot.enabled).then_some("Enable Forge before applying a preset");
    }
    let mut cached = s.browser.user_presets.midi_source.borrow_mut();
    if let Some((old, eligible)) = cached.as_ref()
        && old.as_ptr() == Arc::as_ptr(track)
    {
        return (!*eligible).then_some(NO_TARGET);
    }
    let eligible = ctl.check_forge_assignment(track.id()).is_ok();
    *cached = Some((Arc::downgrade(track), eligible));
    (!eligible).then_some(NO_TARGET)
}

fn apply(
    s: &mut Studio,
    bank: &Arc<Bank>,
    index: usize,
    target: Option<rizz_core::TrackId>,
    revision: u64,
) {
    let Some(id) = target else {
        s.notice = NO_TARGET.into();
        return;
    };
    if !s.browser.user_presets.open
        || (s.page != crate::Page::Browser && !s.layout.float_browser)
        || !s
            .browser
            .user_presets
            .bank
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(b, bank))
        || s.song.doc().tracks().get(s.track).map(|t| t.id()) != Some(id)
        || s.song.ctl.document_revision() != revision
    {
        s.notice = "Track or bank changed · choose the sound again".into();
        return;
    }
    if let Some(reason) = apply_block_reason(s, target) {
        s.notice = reason.into();
        return;
    }
    let Some(sound) = bank.sounds.get(index) else {
        return;
    };
    stop_preview(s);
    s.run(|ctl| ctl.assign_user_preset(id, &sound.preset));
    if s.notice.is_empty() {
        s.forge.open = true;
        s.notice = if s.song.ctl.document_revision() == revision {
            format!(
                "{} is already applied · MIDI unchanged",
                sound.preset.name()
            )
        } else {
            format!(
                "Rack macros use 32-bit precision · {} · MIDI retained · Undo restores the previous sound",
                sound.preset.name()
            )
        };
    }
    s.browser.user_presets.status.clone_from(&s.notice);
}

fn compare_sounds(bank: &Bank, a: usize, b: usize) -> Result<PresetDiff, String> {
    let (Some(sound_a), Some(sound_b)) = (bank.sounds.get(a), bank.sounds.get(b)) else {
        return Err("The selected saved preset is no longer in this bank".into());
    };
    compare_presets(
        compare::neutral_target(),
        sound_a.preset.name(),
        sound_a.preset.patch_json(),
        sound_b.preset.name(),
        sound_b.preset.patch_json(),
    )
}

fn open_compare(s: &mut Studio) {
    let Some(bank) = s.browser.user_presets.bank.clone() else {
        s.notice = "Import a folder of saved Forge presets before comparing".into();
        return;
    };
    s.browser.user_presets.compare = Some(Compare {
        bank,
        a: None,
        b: None,
        showing: false,
        diff: None,
    });
}

fn close_compare(s: &mut Studio) {
    s.browser.user_presets.compare = None;
}

fn change_compare(s: &mut Studio) {
    if let Some(compare) = s.browser.user_presets.compare.as_mut() {
        compare.showing = false;
    }
}

fn show_compare(s: &mut Studio) {
    let Some(compare) = s.browser.user_presets.compare.as_mut() else {
        return;
    };
    let (Some(a), Some(b)) = (compare.a, compare.b) else {
        return;
    };
    if compare.diff.is_none() {
        let result = compare_sounds(compare.bank.as_ref(), a, b);
        compare.diff = Some(result);
    }
    compare.showing = true;
}

fn pick_compare(s: &mut Studio, bank: &Arc<Bank>, index: usize, side: Side) {
    if bank.sounds.get(index).is_none() || !s.browser.user_presets.open {
        return;
    }
    let same_bank = s
        .browser
        .user_presets
        .compare
        .as_ref()
        .is_some_and(|compare| Arc::ptr_eq(&compare.bank, bank));
    if !same_bank {
        s.notice = "Saved preset list changed · choose the presets again".into();
        return;
    }
    let Some(compare) = s.browser.user_presets.compare.as_mut() else {
        return;
    };
    match side {
        Side::A => compare.a = Some(index),
        Side::B => compare.b = Some(index),
    }
    match (compare.a, compare.b) {
        (Some(a), Some(b)) => {
            let result = compare_sounds(compare.bank.as_ref(), a, b);
            compare.diff = Some(result);
            compare.showing = true;
        }
        _ => {
            compare.diff = None;
            compare.showing = false;
        }
    }
}

fn apply_compare(
    s: &mut Studio,
    bank: &Arc<Bank>,
    index: usize,
    target: Option<rizz_core::TrackId>,
    revision: u64,
) {
    let current = s
        .browser
        .user_presets
        .compare
        .as_ref()
        .is_some_and(|compare| {
            compare.showing
                && compare.b == Some(index)
                && Arc::ptr_eq(&compare.bank, bank)
                && compare.diff.as_ref().is_some_and(|diff| diff.is_ok())
        });
    if !current {
        s.notice = "Comparison changed · choose the saved preset again".into();
        return;
    }
    apply(s, bank, index, target, revision);
}

pub(super) fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let state = &s.browser.user_presets;
    let u = p.scale;
    let width = (w - 40. * u).max(300. * u);
    let input_w = (width - 232. * u).max(90. * u);
    if let Some(compare) = &state.compare {
        let current = state
            .bank
            .as_ref()
            .is_some_and(|bank| Arc::ptr_eq(bank, &compare.bank));
        if !current {
            return stale_compare_view(p, w, h);
        }
        if compare.showing {
            let Some(bank) = state.bank.as_ref() else {
                return stale_compare_view(p, w, h);
            };
            return compare_result_view(s, p, w, h, bank, compare);
        }
    }
    let comparing = state.compare.is_some();
    let blocked = state.choosing || state.busy();
    let message = if state.status.is_empty() {
        "Choose a folder of portable Forge sessions or v1 patches (.json). Apply embeds a copy."
    } else {
        state.status.as_str()
    };
    let header = if comparing {
        row()
            .h(32. * u)
            .gap(14. * u)
            .child(
                p.control(
                    "user-preset-compare-back",
                    "← Presets",
                    108.,
                    false,
                    close_compare,
                )
                .label("Back to saved presets without applying anything"),
            )
            .child(p.label("Forge  /  Compare saved presets", 18., 700., p.accent))
    } else {
        row()
            .h(32. * u)
            .gap(14. * u)
            .child(
                p.control(
                    "user-preset-back",
                    if state.from_sounds && s.page == crate::Page::Browser {
                        "← Sounds"
                    } else {
                        "← Browser"
                    },
                    108.,
                    false,
                    |_| {},
                )
                .on_press(back)
                .press_on_return(),
            )
            .child(p.label("Forge  /  User presets", 18., 700., p.accent))
    };
    let mut panel = col()
        .key("user-presets")
        .size(w, h)
        .padding(20. * u)
        .gap(9. * u)
        .fill(p.panel)
        .child(header)
        .child(
            row()
                .gap(8. * u)
                .h(32. * u)
                .child(
                    text_input(&state.path, TextStyle::new(14. * u, 500.))
                        .key("user-preset-path")
                        .label("Preset folder path")
                        .placeholder("Full path to a folder of Forge presets", p.dim)
                        .single_line()
                        .size(input_w, 30. * u)
                        .padding(6. * u)
                        .fill(p.bg)
                        .color(p.ink)
                        .disabled(blocked)
                        .on_edit(|s: &mut Studio| &mut s.browser.user_presets.path)
                        .on_submit(|s: &mut Studio, _| load_path(s)),
                )
                .child(
                    p.control("user-preset-import", "Import", 98., true, load_path)
                        .disabled(blocked),
                )
                .child(
                    p.control("user-preset-browse", "Browse…", 100., false, |_| {})
                        .on_press(browse)
                        .disabled(blocked),
                ),
        )
        .child(
            p.label(message, 13., 550., p.dim)
                .key("user-preset-status")
                .size(width, 36. * u)
                .max_lines(2),
        );
    let Some(bank) = &state.bank else {
        return panel;
    };
    if let Some(compare) = &state.compare {
        let pair_name = |selected: Option<usize>| {
            selected
                .and_then(|index| bank.sounds.get(index))
                .map(|sound| sound.preset.name().to_owned())
                .unwrap_or_else(|| "choose a preset".into())
        };
        let a_name = pair_name(compare.a);
        let b_name = pair_name(compare.b);
        let mut banner = row().gap(8. * u).h(30. * u).child(
            p.label(
                format!(
                    "Saved presets only (not applied) · A: {a_name} · B: {b_name}. Current sound and draft stay unchanged until explicit Apply."
                ),
                13.,
                550.,
                p.dim,
            )
            .key("user-preset-compare-pair")
            .w((width - 118. * u).max(140. * u))
            .max_lines(2),
        );
        if compare.a.is_some() && compare.b.is_some() {
            banner = banner.child(
                p.control(
                    "user-preset-compare-show",
                    "Show",
                    110.,
                    false,
                    show_compare,
                )
                .label("Show differences between the selected saved presets A and B"),
            );
        }
        panel = panel.child(banner);
    }
    let query = state.search.text.to_lowercase();
    let filtered: Vec<_> = bank
        .sounds
        .iter()
        .enumerate()
        .filter(|(_, sound)| {
            (!state.favourites || s.browser.core.is_favourite(sound.preset.path()))
                && sound.search.contains(&query)
        })
        .collect();
    let reserved = if comparing { 275. } else { 236. };
    let count = ((h / u - reserved) / 39.).floor().max(1.) as usize;
    let pages = filtered.len().div_ceil(count).max(1);
    let page = state.page.min(pages - 1);
    let track = s.song.doc().tracks().get(s.track);
    let target = track.map(|t| t.id());
    let revision = s.song.ctl.document_revision();
    let blocker = apply_block_reason(s, target);
    let destination = match blocker {
        Some(reason) => reason.to_owned(),
        None => format!("Apply to: {}", track.map_or("Select a track", |t| t.name())),
    };
    panel = panel.child(
        row()
            .gap(8. * u)
            .h(30. * u)
            .child(
                text_input(&state.search, TextStyle::new(14. * u, 500.))
                    .key("user-preset-search")
                    .label("Filter presets")
                    .placeholder("Filter by sound or filename", p.dim)
                    .single_line()
                    .size(input_w, 30. * u)
                    .padding(6. * u)
                    .fill(p.bg)
                    .color(p.ink)
                    .on_edit(|s: &mut Studio| {
                        let state = &mut s.browser.user_presets;
                        state.page = 0;
                        &mut state.search
                    }),
            )
            .child(p.control(
                "user-preset-favourites",
                "Favourites",
                105.,
                state.favourites,
                |s| {
                    let state = &mut s.browser.user_presets;
                    state.page = 0;
                    state.favourites = !state.favourites;
                },
            ))
            .child(
                p.control("user-preset-issues", "Skipped", 94., false, |s| {
                    let state = &mut s.browser.user_presets;
                    if let Some(bank) = state.bank.as_ref().filter(|b| !b.issues.is_empty()) {
                        state.issue = (state.issue + 1) % bank.issues.len();
                        state.status = format!(
                            "Skipped {}/{}: {}",
                            state.issue + 1,
                            bank.issues.len(),
                            bank.issues[state.issue]
                        );
                    }
                })
                .disabled(bank.issues.is_empty()),
            ),
    );
    let label_w = if comparing {
        input_w
    } else {
        (input_w - 16. * u).max(60. * u)
    };
    let mut nav = row()
        .gap(8. * u)
        .h(30. * u)
        .child(
            p.control("user-preset-prev", "Prev", 64., false, move |s| {
                s.browser.user_presets.page = page.saturating_sub(1)
            })
            .disabled(page == 0),
        )
        .child(
            p.control("user-preset-next", "Next", 64., false, move |s| {
                s.browser.user_presets.page = page + 1
            })
            .disabled(page + 1 >= pages),
        )
        .child(
            p.label(
                format!(
                    "{} matches · {}/{}    /    {destination}",
                    filtered.len(),
                    page + 1,
                    pages,
                ),
                13.,
                650.,
                if blocker.is_some() {
                    p.tokens.warning
                } else {
                    p.accent
                },
            )
            .key("user-preset-target")
            .help(destination)
            .w(label_w)
            .max_lines(1)
            .truncate(),
        );
    if !comparing {
        nav = nav.child(
            p.control("user-preset-compare", "Compare", 64., false, open_compare)
                .label("Compare two saved presets without applying either")
                .help("Show parameter differences between two saved presets. The current sound and Forge draft are not changed."),
        );
    }
    panel = panel.child(nav);
    for (index, sound) in filtered.into_iter().skip(page * count).take(count) {
        let sound = &sound.preset;
        let path = sound.path().to_owned();
        let filename = path.file_name().unwrap_or_default().to_string_lossy();
        let source = match sound.recipe_state() {
            RecipeStateClass::Exact => filename.into_owned(),
            RecipeStateClass::Legacy => format!("Patch / legacy · {filename}"),
        };
        let fav = s.browser.core.is_favourite(&path);
        let bank = bank.clone();
        let action = match state.compare.as_ref() {
            Some(compare) => {
                let chosen_a = compare.a == Some(index);
                let chosen_b = compare.b == Some(index);
                let bank_a = bank.clone();
                let bank_b = bank.clone();
                let a_name = sound.name().to_owned();
                let b_name = sound.name().to_owned();
                row()
                    .gap(4. * u)
                    .h(30. * u)
                    .child(
                        p.control(
                            &format!("user-preset-compare-a-{index}"),
                            "A",
                            48.,
                            chosen_a,
                            move |s| pick_compare(s, &bank_a, index, Side::A),
                        )
                        .label(format!("Compare saved preset {a_name} as A")),
                    )
                    .child(
                        p.control(
                            &format!("user-preset-compare-b-{index}"),
                            "B",
                            48.,
                            chosen_b,
                            move |s| pick_compare(s, &bank_b, index, Side::B),
                        )
                        .label(format!("Compare saved preset {b_name} as B")),
                    )
            }
            None => {
                let button = p
                    .text_button(
                        &format!("user-preset-apply-{index}"),
                        "Apply",
                        108.,
                        true,
                        blocker.is_none(),
                        |_| {},
                    )
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if !tx.key_repeat() && s.browser.user_presets.compare.is_none() {
                            apply(s, &bank, index, target, revision);
                        }
                    })
                    .press_on_return();
                if let Some(reason) = blocker {
                    button
                        .label(format!("Apply {} unavailable: {reason}", sound.name()))
                        .help(reason)
                } else {
                    button
                        .label(format!("Apply {} from {}", sound.name(), sound.path().display()))
                        .help("Apply to the selected track, keeping its MIDI. Undo restores the previous sound.")
                }
            }
        };
        panel = panel.child(
            row()
                .h(30. * u)
                .gap(8. * u)
                .child(
                    p.control(
                        &format!("user-preset-pin-{index}"),
                        if fav { "★" } else { "☆" },
                        44.,
                        fav,
                        move |s| s.browser.core.toggle_favourite(&path),
                    )
                    .label(format!("Favourite {}", sound.name())),
                )
                .child(
                    p.label(sound.name(), 14., 650., p.ink)
                        .w(input_w * 0.5)
                        .max_lines(1),
                )
                .child(
                    p.label(source, 12., 500., p.dim)
                        .w(input_w * 0.5)
                        .max_lines(1),
                )
                .child(action),
        );
    }
    panel
}

fn stale_compare_view(p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let width = (w - 40. * u).max(300. * u);
    col()
        .key("user-presets")
        .size(w, h)
        .padding(20. * u)
        .gap(9. * u)
        .fill(p.panel)
        .child(
            row()
                .h(32. * u)
                .gap(14. * u)
                .child(
                    p.control(
                        "user-preset-compare-back",
                        "← Presets",
                        108.,
                        false,
                        close_compare,
                    )
                    .label("Back to saved presets without applying anything"),
                )
                .child(p.label("Forge  /  Compare saved presets", 18., 700., p.accent)),
        )
        .child(
            p.label(
                "Saved preset list changed — choose the presets again. Nothing was applied; the current sound and Forge draft are unchanged.",
                13.,
                550.,
                p.dim,
            )
            .key("user-preset-compare-stale")
            .role("status")
            .size(width, 54. * u)
            .max_lines(3),
        )
}

fn compare_result_view(
    s: &Studio,
    p: &Palette,
    w: f32,
    h: f32,
    bank: &Arc<Bank>,
    compare: &Compare,
) -> El {
    let u = p.scale;
    let width = (w - 40. * u).max(300. * u);
    let (Some(a_index), Some(b_index)) = (compare.a, compare.b) else {
        return stale_compare_view(p, w, h);
    };
    let (Some(sound_a), Some(sound_b)) = (bank.sounds.get(a_index), bank.sounds.get(b_index))
    else {
        return stale_compare_view(p, w, h);
    };
    let a_name = sound_a.preset.name().to_owned();
    let b_name = sound_b.preset.name().to_owned();
    let current_track = s.song.doc().tracks().get(s.track);
    let current_sound = match current_track {
        Some(track) => {
            let name = rizzdaw_rune::controller::forge::instrument_name(track)
                .unwrap_or_else(|| "no Forge instrument".into());
            format!("Current sound (unchanged): {} · {}", track.name(), name)
        }
        None => "Current sound (unchanged): no track selected".into(),
    };
    let draft_state = if crate::forge::pending(s) {
        "Forge draft or edit active — kept unchanged; Apply is locked until it is applied or cancelled"
    } else if crate::forge::editing(s) {
        "Forge editor session open — kept unchanged"
    } else {
        "No unapplied Forge draft"
    };
    let target = current_track.map(|track| track.id());
    let revision = s.song.ctl.document_revision();
    let blocker = apply_block_reason(s, target);
    let compare_status = if let Some(reason) = blocker {
        reason
    } else if s.browser.user_presets.status.is_empty() {
        "Nothing applied — current sound and Forge draft are unchanged until Apply."
    } else {
        s.browser.user_presets.status.as_str()
    };
    let mut body = col()
        .key("user-presets")
        .size(w, h)
        .padding(20. * u)
        .gap(9. * u)
        .fill(p.panel)
        .child(
            row()
                .h(32. * u)
                .gap(14. * u)
                .child(
                    p.control(
                        "user-preset-compare-back",
                        "← Presets",
                        108.,
                        false,
                        close_compare,
                    )
                    .label("Back to saved presets without applying anything"),
                )
                .child(p.label("Forge  /  Compare saved presets", 18., 700., p.accent)),
        )
        .child(
            p.label(
                format!("Saved preset A (not applied): {a_name}"),
                14.,
                650.,
                p.ink,
            )
            .key("user-preset-compare-a")
            .size(width, 22. * u)
            .max_lines(1),
        )
        .child(
            p.label(
                format!("Saved preset B (not applied): {b_name}"),
                14.,
                650.,
                p.ink,
            )
            .key("user-preset-compare-b")
            .size(width, 22. * u)
            .max_lines(1),
        )
        .child(
            p.label(current_sound, 13., 550., p.dim)
                .key("user-preset-compare-current")
                .size(width, 22. * u)
                .max_lines(1),
        )
        .child(
            p.label(format!("Forge draft: {draft_state}"), 13., 550., p.dim)
                .key("user-preset-compare-draft")
                .size(width, 22. * u)
                .max_lines(1),
        )
        .child(
            p.label(compare_status, 12., 500., p.dim)
                .key("user-preset-compare-status")
                .size(width, 22. * u)
                .max_lines(1),
        );
    let ok = compare
        .diff
        .as_ref()
        .and_then(|result| result.as_ref().ok());
    let summary = match &compare.diff {
        Some(Ok(diff)) => diff.summary(),
        Some(Err(error)) => format!("Cannot compare these saved presets: {error}"),
        None => "Comparison unavailable — choose the saved presets again.".into(),
    };
    let summary_key = if ok.is_some() {
        "user-preset-compare-summary"
    } else {
        "user-preset-compare-unavailable"
    };
    body = body.child(
        p.label(
            summary.clone(),
            14.,
            650.,
            if ok.is_some() { p.ink } else { p.dim },
        )
        .key(summary_key)
        .role("status")
        .label(summary)
        .size(width, 24. * u)
        .max_lines(2),
    );
    let stacked_actions = width < 440. * u;
    let action_height = if stacked_actions { 118. * u } else { 32. * u };
    if let Some(diff) = ok {
        body = body.child(
            p.label(diff.identical_message(), 13., 550., p.dim)
                .key("user-preset-compare-identical")
                .size(width, 40. * u)
                .max_lines(2),
        );
    }
    if let Some(diff) = ok
        && !diff.identical_sound()
    {
        let mut list = col()
            .key("user-preset-compare-differences")
            .w(width)
            .gap(4. * u);
        for (index, change) in diff.details.iter().enumerate() {
            list = list.child(
                p.label(
                    format!("{}: A {} → B {}", change.caption, change.a, change.b),
                    13.,
                    550.,
                    p.ink,
                )
                .key(format!("user-preset-compare-scalar-{index}"))
                .w(width)
                .max_lines(1),
            );
        }
        if diff.omitted_change_count > 0 {
            list = list.child(
                p.label(
                    format!(
                        "{} more scalar difference{} not listed",
                        diff.omitted_change_count,
                        if diff.omitted_change_count == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ),
                    12.,
                    500.,
                    p.dim,
                )
                .key("user-preset-compare-scalar-more")
                .w(width),
            );
        }
        for route in &diff.route_details {
            list = list.child(
                p.label(
                    format!("Matrix {}: A {} → B {}", route.slot, route.a, route.b),
                    13.,
                    550.,
                    p.ink,
                )
                .key(format!("user-preset-compare-route-{}", route.slot))
                .w(width)
                .max_lines(1),
            );
        }
        if diff.rate_pattern_change_count > 0 {
            list = list.child(
                p.label(
                    format!(
                        "{} LFO rate-pattern topolog{} differ (step/rate structure)",
                        diff.rate_pattern_change_count,
                        if diff.rate_pattern_change_count == 1 {
                            "y"
                        } else {
                            "ies"
                        }
                    ),
                    12.,
                    500.,
                    p.dim,
                )
                .key("user-preset-compare-rate")
                .w(width),
            );
        }
        if diff.preset_identity_changed {
            list = list.child(
                p.label(
                    "Embedded preset label metadata also differs; labels do not change sound settings.",
                    12.,
                    500.,
                    p.dim,
                )
                .key("user-preset-compare-label")
                .w(width),
            );
        }
        let detail_h = (h - (320. * u + action_height)).max(60. * u);
        body = body.child(
            col()
                .key("user-preset-compare-scroll")
                .size(width, detail_h)
                .scroll(rune::ScrollSpec::default())
                .child(list),
        );
    }
    let mut actions = if stacked_actions {
        col()
            .key("user-preset-compare-actions")
            .w(width)
            .gap(6. * u)
    } else {
        row()
            .key("user-preset-compare-actions")
            .h(32. * u)
            .gap(8. * u)
    };
    actions = actions
        .child(
            p.control(
                "user-preset-compare-change",
                "Change presets",
                118.,
                false,
                change_compare,
            )
            .label("Choose different saved presets A and B without applying anything"),
        )
        .child(
            p.control(
                "user-preset-compare-cancel",
                "Close without applying",
                150.,
                false,
                close_compare,
            )
            .label("Close comparison without applying anything; current sound and Forge draft stay unchanged"),
        );
    if ok.is_some() {
        let mut apply_button = p
            .control(
                "user-preset-compare-apply",
                &format!("Apply B: {b_name}"),
                132.,
                true,
                {
                    let bank = Arc::clone(bank);
                    move |s: &mut Studio| apply_compare(s, &bank, b_index, target, revision)
                },
            )
            .label(format!(
                "Apply saved preset B {b_name} to the selected track; replaces the current sound with one undo step"
            ));
        if let Some(reason) = blocker {
            apply_button = apply_button
                .disabled(true)
                .label(format!(
                    "Apply saved preset B {b_name} unavailable: {reason}"
                ))
                .help(reason);
        } else {
            apply_button = apply_button.help(
                "Apply saved preset B to the selected track through the ordinary Apply path; current Forge mappings and automation are preserved by that host path, and Undo restores the previous sound.",
            );
        }
        actions = actions.child(apply_button);
    }
    body.child(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    use std::time::{Duration, Instant};

    fn isolated_runtime() -> anyhow::Result<(Runtime<Studio>, PathBuf)> {
        let song_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = crate::Score::load(&song_path, true)?;
        let config = std::env::temp_dir().join(format!(
            "rizzdaw-user-preset-compare-test-{}",
            rizz_core::ProjectId::new()
        ));
        std::fs::create_dir_all(&config)?;
        let mut studio = Studio::new(song);
        studio.browser = crate::browser::State::new(&config);
        studio.browser.mode = crate::browser::Mode::Project;
        let rt = Runtime::new(studio, crate::view, (1920., 1080.), Env::new(true, 1.));
        Ok((rt, config))
    }

    fn key(rt: &mut Runtime<Studio>, key: rune::Key) {
        let event = rune::KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn open_bank(rt: &mut Runtime<Studio>, folder: &std::path::Path) -> anyhow::Result<()> {
        rt.state.switch(crate::Page::Browser);
        // Only the folder scan needs polling in this isolated browser test.
        rt.poll = Some(|s, _, tx| poll(s, tx));
        rt.frame(0.016);
        rt.click("browser-user-bank");
        rt.frame(0.016);
        rt.click("user-preset-path");
        key(rt, rune::Key::Text(folder.to_str().unwrap().into()));
        rt.click("user-preset-import");
        let start = Instant::now();
        while rt.find("user-preset-apply-2").is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "{}",
                rt.state.notice
            );
            rt.frame(0.016);
            std::thread::yield_now();
        }
        Ok(())
    }

    #[test]
    fn saved_preset_compare_is_read_only_cancels_and_applies_with_undo_redo_reopen()
    -> anyhow::Result<()> {
        let (mut rt, root) = isolated_runtime()?;
        let folder = root.join("Saved sounds");
        std::fs::create_dir(&folder)?;
        let alpha = r#"{"version":1,"preset":"Alpha","set":{"osc1.pos":0.2,"filter1.cutoff":0.3}}"#;
        let beta = r#"{"version":1,"preset":"Beta","set":{"osc1.pos":0.2,"filter1.cutoff":0.6},"route":[{"slot":1,"source":"velocity","dest":"osc1.pos","depth":0.2}]}"#;
        let twin = r#"{"version":1,"preset":"Twin","set":{"osc1.pos":0.2,"filter1.cutoff":0.3}}"#;
        std::fs::write(folder.join("Alpha.json"), alpha)?;
        std::fs::write(folder.join("Beta.json"), beta)?;
        std::fs::write(folder.join("Twin.json"), twin)?;
        let source = crate::Controller::create(&root.join("Compare Session.rizz"))?;
        rt.state.song = crate::Score::load(&source, true)?;
        let id = rt.state.song.ctl.add_forge_track("Wobble 1/8T")?;
        rt.state.song.reindex();
        let index = rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .position(|track| track.id() == id)
            .unwrap();
        rt.state.select_track(index);
        open_bank(&mut rt, &folder)?;
        let before = rt.state.song.doc().clone();
        let revision = rt.state.song.ctl.document_revision();
        let undo_len = rt.state.song.ctl.undo_stack().undo_len();
        let clips_len = before.track(id).unwrap().clips().len();
        let slot = before.track(id).unwrap().native_instrument().unwrap().id;

        // Choosing saved presets A and B must not touch the document, undo
        // history, active sound or Forge draft.
        rt.click("user-preset-compare");
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-a-0").is_some());
        assert!(rt.find("user-preset-apply-0").is_none());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        rt.click("user-preset-compare-a-0");
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-apply").is_none());
        rt.click("user-preset-compare-b-1");
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-apply").is_some());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_len);
        let diff = rt
            .state
            .browser
            .user_presets
            .compare
            .as_ref()
            .and_then(|compare| compare.diff.as_ref())
            .and_then(|diff| diff.as_ref().ok())
            .expect("saved preset diff");
        assert_eq!(diff.scalar_change_count, 1);
        assert_eq!(diff.route_change_count, 1);
        assert_eq!(diff.route_details.len(), 1);
        assert_eq!(diff.route_details[0].slot, 1);
        assert_eq!(
            diff.details
                .iter()
                .map(|change| change.key)
                .collect::<Vec<_>>(),
            vec!["filter1.cutoff"]
        );

        // A second saved preset with the same sound parameters is reported
        // honestly as identical, even though its embedded label differs.
        rt.click("user-preset-compare-change");
        rt.frame(0.016);
        rt.click("user-preset-compare-b-2");
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-identical").is_some());
        let twin_diff = rt
            .state
            .browser
            .user_presets
            .compare
            .as_ref()
            .and_then(|compare| compare.diff.as_ref())
            .and_then(|diff| diff.as_ref().ok())
            .expect("twin preset diff");
        assert!(twin_diff.identical_sound());
        assert!(twin_diff.preset_identity_changed);
        assert!(twin_diff.details.is_empty());
        assert!(twin_diff.route_details.is_empty());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));

        // Closing the comparison without applying changes nothing and returns
        // to the ordinary preset list.
        rt.click("user-preset-compare-cancel");
        rt.frame(0.016);
        assert!(rt.state.browser.user_presets.compare.is_none());
        assert!(rt.find("user-preset-apply-1").is_some());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_len);

        // The compare diff for A=Alpha, B=Beta again, then an active host
        // gesture blocks Apply and explains why without mutating anything.
        rt.click("user-preset-compare");
        rt.frame(0.016);
        rt.click("user-preset-compare-a-0");
        rt.frame(0.016);
        rt.click("user-preset-compare-b-1");
        rt.frame(0.016);
        rt.state.song.ctl.begin_gesture("compare guard");
        rt.frame(0.016);
        rt.click("user-preset-compare-apply");
        rt.frame(0.016);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        rt.state.song.ctl.end_gesture();
        rt.frame(0.016);

        // Explicit Apply from the comparison uses the ordinary host Apply:
        // one undoable document edit, retained clips/slot, no other changes.
        rt.click("user-preset-compare-apply");
        rt.frame(0.016);
        let applied = rt.state.song.doc().clone();
        let track = applied.track(id).unwrap();
        let patch: serde_json::Value =
            serde_json::from_str(&track.native_instrument().unwrap().patch_json)?;
        assert_eq!(patch["preset"], "Beta");
        assert_eq!(patch["set"]["filter1.cutoff"], 0.6);
        assert_eq!(track.native_instrument().unwrap().id, slot);
        assert_eq!(track.clips().len(), clips_len);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_len + 1);
        rt.click("user-preset-compare-apply");
        rt.frame(0.016);
        assert!(
            rt.state.notice.contains("already applied"),
            "{}",
            rt.state.notice
        );
        assert!(!rt.state.notice.contains("Undo"));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_len + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.state.song.ctl.redo()?);
        assert!(std::sync::Arc::ptr_eq(&applied, rt.state.song.doc()));

        // Cold reopen sees the applied sound intact.
        let reopened = crate::Controller::open(rt.state.song.ctl.save_copy()?, true)?;
        let owner = reopened.project().track(id).unwrap();
        let reopened_patch: serde_json::Value =
            serde_json::from_str(&owner.native_instrument().unwrap().patch_json)?;
        assert_eq!(reopened_patch, patch);
        assert_eq!(owner.clips().len(), clips_len);
        drop(rt);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn stale_bank_and_incompatible_diff_never_offer_apply() -> anyhow::Result<()> {
        let (mut rt, root) = isolated_runtime()?;
        let folder = root.join("Saved sounds");
        std::fs::create_dir(&folder)?;
        let alpha = r#"{"version":1,"preset":"Alpha","set":{"osc1.pos":0.2}}"#;
        let beta = r#"{"version":1,"preset":"Beta","set":{"osc1.pos":0.4}}"#;
        let gamma = r#"{"version":1,"preset":"Gamma","set":{"osc1.pos":0.6}}"#;
        std::fs::write(folder.join("Alpha.json"), alpha)?;
        std::fs::write(folder.join("Beta.json"), beta)?;
        std::fs::write(folder.join("Gamma.json"), gamma)?;
        let source = crate::Controller::create(&root.join("Stale Session.rizz"))?;
        rt.state.song = crate::Score::load(&source, true)?;
        let id = rt.state.song.ctl.add_forge_track("Wobble 1/8T")?;
        rt.state.song.reindex();
        let index = rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .position(|track| track.id() == id)
            .unwrap();
        rt.state.select_track(index);
        // This scan only has three presets; wait on the third Apply row.
        open_bank(&mut rt, &folder)?;
        let before = rt.state.song.doc().clone();
        rt.click("user-preset-compare");
        rt.frame(0.016);
        rt.click("user-preset-compare-a-0");
        rt.frame(0.016);
        rt.click("user-preset-compare-b-1");
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-apply").is_some());

        // A replaced bank snapshot is stale: no diff and no Apply action.
        let old_bank = rt.state.browser.user_presets.bank.take().unwrap();
        rt.update(|s, _| {
            s.browser.user_presets.bank = Some(Arc::new(Bank {
                sounds: Vec::new(),
                issues: Vec::new(),
            }));
        });
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-stale").is_some());
        assert!(rt.find("user-preset-compare-apply").is_none());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));

        // Restoring the exact captured bank lets the same pair render again;
        // an incompatible preset error is disclosed without offering Apply.
        rt.update(|s, _| {
            s.browser.user_presets.bank = Some(old_bank);
        });
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-apply").is_some());
        rt.update(|s, _| {
            if let Some(compare) = s.browser.user_presets.compare.as_mut() {
                compare.diff = Some(Err("unsupported future Forge patch".into()));
            }
        });
        rt.frame(0.016);
        assert!(rt.find("user-preset-compare-unavailable").is_some());
        assert!(rt.find("user-preset-compare-apply").is_none());
        assert!(rt.find("user-preset-compare-cancel").is_some());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));

        rt.click("user-preset-compare-cancel");
        rt.frame(0.016);
        assert!(rt.state.browser.user_presets.compare.is_none());
        drop(rt);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }
}
