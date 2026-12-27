//! Interactive arrangement explorer, using the real document and native Rune shapes.
#![forbid(unsafe_code)]

#[cfg(feature = "workspace-experimental")]
#[path = "../studio/audio_panel.rs"]
mod audio_panel;
#[cfg(feature = "workspace-experimental")]
#[path = "../studio/discovery.rs"]
mod discovery;
#[path = "../studio/dock.rs"]
mod dock;
#[cfg(feature = "workspace-experimental")]
#[path = "../studio/eq_panel.rs"]
mod eq_panel;
#[cfg(feature = "workspace-experimental")]
#[path = "../studio/eq_response.rs"]
mod eq_response;
#[path = "../studio/fit.rs"]
mod fit;
#[path = "../studio/float.rs"]
mod float;
#[cfg(feature = "workspace-experimental")]
#[path = "../studio/grain_panel.rs"]
mod grain_panel;
#[cfg(test)]
#[path = "../studio/journey.rs"]
mod journey;
#[cfg(test)]
#[path = "../studio/keyboard_ownership.rs"]
mod keyboard_ownership;
#[path = "../studio/layout.rs"]
mod layout;
#[path = "../studio/link.rs"]
mod link;
#[cfg(target_os = "macos")]
#[path = "../studio/macos.rs"]
mod macos;
#[cfg(feature = "manifold-experimental")]
#[allow(dead_code)]
#[path = "../studio/manifold/mod.rs"]
mod manifold;
#[cfg(feature = "manifold-experimental")]
#[path = "../studio/native_part.rs"]
mod native_part;
#[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
#[path = "../studio/pattern_panel.rs"]
mod pattern_panel;
#[path = "../studio/projmeta.rs"]
mod projmeta;
#[path = "../studio/recents.rs"]
mod recents;
#[path = "../studio/templates.rs"]
mod templates;
#[path = "../studio/tour.rs"]
mod tour;
#[path = "../studio/typing.rs"]
mod typing;
#[cfg(feature = "workspace-experimental")]
#[path = "../studio/visuals.rs"]
mod visuals;
#[path = "../studio/welcome.rs"]
mod welcome;
#[cfg(feature = "workspace-experimental")]
#[path = "../studio/workspace.rs"]
mod workspace;
#[cfg(feature = "workspace-experimental")]
#[path = "../studio/workspace_ui/mod.rs"]
mod workspace_ui;
use link::AppPaths;
#[cfg(feature = "workspace-experimental")]
use rizzdaw_rune::design;
type Session = Studio;

#[path = "../studio/art.rs"]
mod art;
#[path = "../studio/automation.rs"]
mod automation;
#[path = "../studio/board.rs"]
mod board;
#[path = "../studio/bottom.rs"]
mod bottom;
#[path = "../studio/bounce.rs"]
mod bounce;
#[path = "../studio/browser.rs"]
mod browser;
#[path = "../studio/browser_forge.rs"]
mod browser_forge;
#[path = "../studio/collect.rs"]
mod collect;
#[path = "../studio/commands.rs"]
mod commands;
#[path = "../studio/comp.rs"]
mod comp;
#[path = "../studio/drums.rs"]
mod drums;
#[path = "../studio/edit.rs"]
mod edit;
#[path = "../studio/forge.rs"]
mod forge;
#[path = "../studio/fx.rs"]
mod fx;
#[path = "../studio/ideas.rs"]
mod ideas;
#[path = "../studio/macro_lanes.rs"]
mod macro_lanes;
#[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
#[path = "../studio/man_canvas.rs"]
mod man_canvas;
#[path = "../studio/menus.rs"]
mod menus;
#[path = "../studio/midiin.rs"]
mod midiin;
#[path = "../studio/mix.rs"]
mod mix;
#[path = "../studio/notes.rs"]
mod notes;
#[path = "../studio/output.rs"]
mod output;
#[path = "../studio/performance_capture.rs"]
mod performance_capture;
#[path = "../studio/performance_take.rs"]
mod performance_take;
#[path = "../studio/plugins.rs"]
mod plugins;
#[path = "../studio/precision.rs"]
mod precision;
#[cfg(any(test, feature = "workspace-experimental"))]
#[path = "../studio/presentation.rs"]
mod presentation;
#[path = "../studio/recent_actions.rs"]
mod recent_actions;
#[path = "../studio/record.rs"]
mod record;
#[path = "../studio/relink.rs"]
mod relink;
#[path = "../studio/routing.rs"]
mod routing;
#[path = "../studio/sampler.rs"]
mod sampler;
#[path = "../studio/score.rs"]
mod score;
#[path = "../studio/session.rs"]
mod session;
#[path = "../studio/settings.rs"]
mod settings;
#[cfg(test)]
#[path = "../studio/startup_integrity.rs"]
mod startup_integrity;
#[path = "../studio/stretch.rs"]
mod stretch;
#[path = "../studio/takes.rs"]
mod takes;
#[path = "../studio/time_selection.rs"]
mod time_selection;
#[path = "../studio/timeline_tools.rs"]
mod timeline_tools;
#[path = "../studio/tracks.rs"]
mod tracks;
use art::*;
use rizzdaw_rune::controller::Controller;
use rune::{AppSpec, Cx, El, Live, LiveText, Tx, el};
use score::Score;
use session::{Page, Transition};
use std::cell::Cell;
use std::path::PathBuf;

impl Palette {
    /// Keep the standard control face for actions that also move Rune focus.
    fn control_tx(
        &self,
        key: &str,
        name: &str,
        width: f32,
        active: bool,
        action: impl Fn(&mut Studio, &mut Tx) + 'static,
    ) -> El {
        self.control(key, name, width, active, |_| {}).on_press(
            move |s: &mut Studio, tx: &mut Tx| {
                let before = (s.first, s.zoom, s.left);
                action(s, tx);
                if before != (s.first, s.zoom, s.left) {
                    tx.instant();
                }
            },
        )
    }
}

pub struct Studio {
    dock: dock::State,
    paths: AppPaths,
    link: link::State,
    ideas: ideas::State,
    takes: takes::State,
    settings: settings::State,
    tracks: tracks::State,
    plugins: plugins::State,
    record: record::State,
    midiin: midiin::State,
    automation: automation::State,
    automation_copy: Option<automation::range::Phrase>,
    bounce: bounce::State,
    comp: comp::State,
    relink: relink::State,
    collect: collect::State,
    stretch: stretch::State,
    browser: browser::State,
    sampler: sampler::State,
    timeline: timeline_tools::State,
    recent: performance_capture::State,
    performance_take: performance_take::State,
    routing: routing::State,
    commands: commands::State,
    menus: menus::State,
    target: Option<rizzdaw_rune::controller::save::SaveTarget>,
    saving: Option<rizzdaw_rune::controller::save::SaveFlight>,
    notes: notes::State,
    drums: drums::State,
    recovery: rizzdaw_rune::controller::recovery::Recovery,
    session_id: rizz_core::ProjectId,
    project_path: session::PathState,
    edit: edit::State,
    output: output::State,
    mix: mix::State,
    fx: fx::State,
    forge: forge::State,
    typing: typing::State,
    #[cfg(feature = "manifold-experimental")]
    native: native_part::State,
    page: Page,
    prompt: Option<Transition>,
    ui_zoom: f32,
    allow_close: bool,
    frame: Option<rizzdaw_rune::controller::Telemetry>,
    song: Score,
    style: Style,
    track: usize,
    clip: usize,
    anchor: i64,
    first: usize,
    visible_rows: Cell<usize>,
    lane_height: art::LaneHeight,
    scroll_remainder: f32,
    left: f32,
    zoom: usize,
    layout: layout::Layout,
    /// Roving cursor of the bottom-tab group; `None` follows the active tab.
    /// Runtime-only — never persisted.
    bottom_tab_cursor: Option<layout::BottomTab>,
    /// Runtime-only cursor for the bottom panel's Zoom / Float toolbar.
    bottom_float_cursor: bool,
    #[cfg(feature = "workspace-experimental")]
    workspace: workspace::State,
    #[cfg(feature = "workspace-experimental")]
    audio_panel: audio_panel::State,
    #[cfg(feature = "workspace-experimental")]
    discovery: discovery::State,
    #[cfg(feature = "workspace-experimental")]
    float_group: float::GroupState,
    #[cfg(feature = "workspace-experimental")]
    eq_panel: eq_panel::State,
    #[cfg(feature = "workspace-experimental")]
    grain_panel: grain_panel::State,
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    pattern_panel: pattern_panel::State,
    /// Live handles of open floating windows, keyed by panel; runtime-only.
    float_handles: std::collections::HashMap<&'static str, rune::WindowHandle>,
    /// Startup work-area fit; runtime-only, evaluated once.
    fit: fit::State,
    cursor: Live<[f32; 2]>,
    readout: LiveText,
    beat_marker: Live<[f32; 2]>,
    beat_spacing: Cell<f32>,
    viewport: Cell<(f32, f32, f32)>,
    playing: bool,
    position: i64,
    // Even a matching tick may be the first A in A → B → A. Keep the
    // editor target until acknowledged playback, including through fades.
    stopped_seek: Option<i64>,
    follow: bool,
    master: [Live<[f32; 2]>; 2],
    lane_meters: art::channel::Meters,
    meter_width: Cell<f32>,
    lost: bool,
    null: bool,
    /// The silent driver was chosen deliberately this session (Settings ->
    /// Use silent driver), as opposed to the automatic null fallback a
    /// missing or failing device produces. Session-only like the silence
    /// itself: intentional null suppresses every hardware reapply, automatic
    /// null never does. The two must never be confused — an automatic
    /// fallback that acted intentional would strand the musician in silence.
    null_explicit: bool,
    pending: u8,
    notice: String,
    /// Startup welcome hub; replaces the studio chrome until entered.
    welcome: Option<welcome::State>,
    /// Template chosen for the next New-project transition.
    pending_template: Option<&'static templates::TemplateSpec>,
    /// First-run guided tour overlay state.
    tour: Option<tour::State>,
    /// Last window title pushed to the OS — avoids redundant title churn.
    last_title: String,
}

/// Where blank startups live: a real folder the musician can find, with a
/// timestamped name so nothing ever collides or needs overwriting. The file
/// is created by the ordinary `Controller::create` path, which means Ctrl+S
/// and autosave work from the first second — no untitled-project limbo.
/// The musician's project home: Documents\RizzDAW Projects where the
/// platform has a Documents folder, the app-data directory otherwise. New
/// projects default here — never beside the bundled demo inside the install
/// tree, which is read-only in real deployments and is nobody's project home.
pub(crate) fn projects_dir() -> PathBuf {
    // Tests must be hermetic: never create directories inside the real
    // Documents folder, exactly as Studio::new never loads the real layout.
    if cfg!(test) {
        return std::env::temp_dir()
            .join("rizzdaw-test-projects")
            .join("RizzDAW Projects");
    }
    documents_dir()
        .unwrap_or_else(|| link::AppPaths::local().local.clone())
        .join("RizzDAW Projects")
}

/// The musician's real Documents folder on Windows. `directories`' user-dirs
/// resolution goes through SHGetKnownFolderPath(FOLDERID_Documents), which
/// follows OneDrive Known Folder Move redirection — USERPROFILE\Documents is
/// simply wrong whenever the folder has been redirected, and projects would
/// land in a phantom directory the musician never sees. When the platform has
/// no Documents folder at all the caller falls back to the app-data directory.
fn documents_dir() -> Option<PathBuf> {
    // One always-compiled function, no platform split: `directories` resolves
    // Documents through the platform's own mechanism everywhere — on Windows
    // SHGetKnownFolderPath (following OneDrive redirection), on Linux the
    // xdg-user-dirs configuration. There is deliberately no USERPROFILE or
    // HOME fallback: those guesses construct a phantom Documents folder
    // whenever the real one is redirected, silently splitting the musician's
    // projects across two locations. An unresolvable Documents folder is an
    // honest None, and the caller falls back to the app-data directory.
    directories::UserDirs::new().and_then(|dirs| dirs.document_dir().map(PathBuf::from))
}

fn blank_project_path() -> PathBuf {
    let stamp = rizz_persist::autosave::format_utc_compact(std::time::SystemTime::now());
    projects_dir().join(format!("New Project {stamp}.rizz"))
}

fn create_startup_project(path: &std::path::Path) -> anyhow::Result<Score> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (published, generation) = Controller::create_reviewed(path)?;
    let null = cfg!(test) || std::env::var("RIZZ_AUDIO").as_deref() == Ok("0");
    Score::load_generation(&published, null, Some(generation))
}

// Only the implicit Welcome backdrop is optional. Never reinterpret a
// musician's explicit or recent project as a request for a new document.
fn welcome_backdrop(demo: PathBuf) -> anyhow::Result<Score> {
    if demo.is_file() {
        Score::open(&demo)
    } else {
        Score::welcome_blank(&blank_project_path())
    }
}

#[cfg(test)]
mod backdrop_tests {
    use super::welcome_backdrop;

    #[test]
    fn startup_does_not_adopt_an_existing_generation() -> anyhow::Result<()> {
        let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = root
            .path()
            .join("Projects/New Project 20261227T000000000Z.rizz");
        let created = super::create_startup_project(&path)?;
        let id = created.doc().meta().id;
        drop(created);
        let original = std::fs::read(&path)?;
        assert!(super::create_startup_project(&path).is_err());
        assert_eq!(std::fs::read(&path)?, original);
        assert_eq!(super::Score::load(&path, true)?.doc().meta().id, id);
        Ok(())
    }

    #[test]
    fn startup_refuses_replacement_between_publish_and_open() -> anyhow::Result<()> {
        let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (path, generation) =
            super::Controller::create_reviewed(&root.path().join("Boot.rizz"))?;
        let original = root.path().join("Original.rizz");
        std::fs::rename(&path, &original)?;
        super::Controller::create(&path)?;
        let replacement = std::fs::read(&path)?;
        assert!(super::Score::load_generation(&path, true, Some(generation)).is_err());
        assert_eq!(std::fs::read(&path)?, replacement);
        super::Score::load_generation(&original, true, Some(generation))?;
        Ok(())
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn template_without_a_target_keeps_an_editable_unsaved_document() -> anyhow::Result<()> {
        let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = root.path().join("New.rizz");
        let mut studio = super::Studio::new(super::create_startup_project(&path)?);
        let original = std::fs::read(&path)?;
        studio.target = None;
        studio.pending_template = super::templates::by_id("electronic");
        super::apply_pending_template(&mut studio);
        assert!(studio.pending_template.is_none());
        assert!(studio.notice.contains("Save As"));
        assert_eq!(studio.song.doc().tempo().get(), 124.);
        assert!(studio.song.ctl.undo_stack().is_dirty());
        assert_eq!(std::fs::read(&path)?, original);
        let copy = root.path().join("Rescued.rizz");
        studio.song.ctl.save_as(&copy)?;
        assert_eq!(super::Score::load(&copy, true)?.doc().tempo().get(), 124.);
        assert_eq!(std::fs::read(&path)?, original);
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn template_does_not_overwrite_a_replacement_after_adoption() -> anyhow::Result<()> {
        let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = root.path().join("New.rizz");
        let mut studio = super::Studio::new(super::create_startup_project(&path)?);
        assert!(studio.target.is_some());
        let original = std::fs::read(&path)?;
        let moved = root.path().join("Moved.rizz");
        std::fs::rename(&path, &moved)?;
        super::Controller::create(&path)?;
        let replacement = std::fs::read(&path)?;
        assert_ne!(replacement, original);
        studio.pending_template = super::templates::by_id("electronic");
        super::apply_pending_template(&mut studio);
        assert!(studio.notice.contains("unconfirmed"));
        assert!(studio.song.ctl.undo_stack().is_dirty());
        assert_eq!(std::fs::read(&path)?, replacement);
        assert_eq!(std::fs::read(&moved)?, original);
        Ok(())
    }

    #[test]
    fn portable_launch_has_no_published_backdrop() -> anyhow::Result<()> {
        let missing = std::env::current_exe().unwrap().join("missing-demo");
        for _ in 0..2 {
            let song = welcome_backdrop(missing.clone())?;
            assert_eq!(song.clips, 0);
            assert!(!song.ctl.source().try_exists()?);
            assert!(!song.ctl.undo_stack().is_dirty());
        }
        Ok(())
    }

    #[test]
    fn existing_invalid_project_is_not_replaced_by_blank() {
        let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(welcome_backdrop(file).is_err());
    }
}

/// Apply the pending template (if any) through the public edit API and save
/// the result in place, so template projects never open half-configured or
/// dirty. Failures degrade gracefully: the project is still valid, just less
/// configured — the notice explains.
pub(crate) fn apply_pending_template(s: &mut Studio) {
    let Some(spec) = s.pending_template.take() else {
        return;
    };
    let outcome = templates::apply(&mut s.song.ctl, spec);
    match outcome {
        Ok(()) => {
            let Some(target) = &mut s.target else {
                s.notice = "Template changes are in memory only. Use Save As.".into();
                return;
            };
            if let Err(e) = target.save(&mut s.song.ctl) {
                // A failed verification can occur after replacement. Don't claim
                // either success or rollback when the on-disk result is unknown.
                s.notice = format!("Template save unconfirmed. Use Save As. {e:#}");
            }
        }
        Err(e) => {
            s.notice = format!("Template incomplete: {e:#}");
        }
    }
}

/// The first non-flag argument naming a project file is the positional
/// project path. Framework and verification flags (`--snap`, `--tree`,
/// `--size`, ...) and their values must never be mistaken for it, so a
/// candidate must both avoid the dash prefix and carry the project
/// extension; everything after a bare `--` is positional by convention.
fn positional_project_arg() -> Option<PathBuf> {
    let mut after_separator = false;
    for arg in std::env::args_os().skip(1) {
        if after_separator {
            return Some(PathBuf::from(arg));
        }
        if arg == "--" {
            after_separator = true;
            continue;
        }
        let text = arg.to_string_lossy();
        if text.starts_with('-') {
            continue;
        }
        let lower = text.to_lowercase();
        if lower.ends_with(".rizz") || lower.ends_with(".rizz.json") {
            return Some(PathBuf::from(arg));
        }
    }
    None
}

/// In-place saving may only target a plain file exactly where the musician
/// pointed. Links, junctions and other reparse points keep the explicit
/// Save As flow: replacing the alias would destroy it rather than update the
/// document, and writing through it would silently retarget the link. The
/// controller already rejects recovery artifacts, reserved names and foreign
/// generations; this is the entry-point half of the contract.
fn adoptable_source(path: &std::path::Path) -> bool {
    // Recovery artifacts are never save targets: a musician recovering
    // unsaved work must not have Ctrl+S write back into the checkpoint —
    // the first save chooses its real destination through Save As. This is
    // deliberately narrower than the recents history filter: a project that
    // genuinely lives in a temp directory is still a project.
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && (name.contains(".rune_")
            || name.starts_with("Rune Backup ")
            || name.starts_with("Rune Copy "))
    {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_file() && !meta.file_type().is_symlink()
}

/// Reopen the musician's remembered hardware output. Boot always opens the
/// system default first; when Settings persisted a deliberate
/// device/rate/buffer choice, reapply it here. A missing device leaves the
/// already-running default untouched (replace_output stages before swapping)
/// and explains itself — the safe fallback is a working output, never
/// silence. Three explicit states suppress the reapply: the env-forced null
/// driver (RIZZ_AUDIO=0), the deliberately chosen silent driver, and the
/// absence of any memory. Automatic null fallback does NOT suppress it —
/// that silence is an accident to recover from, not a choice to honor.
///
/// This runs at process boot and after session rebuilds, never inside
/// Studio::new itself: the constructor loads layout.json from disk, which a
/// project transition must not re-read — the live, possibly unflushed memory
/// carried across the rebuild is the only correct source.
pub(crate) fn reapply_remembered_output(s: &mut Studio) {
    // No cfg!(test) clause here on purpose: the reapply is inert in tests
    // anyway because test layouts are hermetic and carry no memory, and the
    // clause would make the suppression logic itself untestable.
    let env_null = std::env::var("RIZZ_AUDIO").as_deref() == Ok("0");
    if env_null || s.null_explicit {
        return;
    }
    let remembered = s.layout.audio_device_id.is_some()
        || s.layout.audio_device_name.is_some()
        || s.layout.audio_sample_rate.is_some()
        || s.layout.audio_buffer_size.is_some();
    if !remembered {
        return;
    }
    let request = rizz_audio_io::AudioSettings {
        device_id: s.layout.audio_device_id.clone(),
        device_name: s.layout.audio_device_name.clone(),
        sample_rate: s.layout.audio_sample_rate,
        buffer_size: s.layout.audio_buffer_size,
    };
    if let Err(e) = s.song.ctl.configure_output(Some(request)) {
        s.notice = if s.null {
            format!(
                "Remembered audio output unavailable ({e:#}) — playback is silent; open Settings to retry or choose another device"
            )
        } else {
            format!(
                "Remembered audio output unavailable ({e:#}) — using the system default; open Settings to retry or choose another device"
            )
        };
        return;
    }
    s.lost = false;
    s.null = s.song.ctl.telemetry().null_audio;
    if !s.null && s.notice == SILENT_NOTICE {
        s.notice.clear();
    }
}

const SILENT_NOTICE: &str = "To hear your project, open Settings → Retry output";

impl Studio {
    fn new(mut song: Score) -> Self {
        let null = song.ctl.telemetry().null_audio;
        let paths = AppPaths::local();
        let browser = browser::State::new(&paths.local);
        // Tests must be hermetic: never load the user's real layout state.
        let layout = if cfg!(test) {
            layout::Layout::default()
        } else {
            layout::Layout::load(&paths.local)
        };
        // Appearance is app chrome, so it is applied before the first frame;
        // shared windows observe the same process-wide accent override when
        // they construct their own palettes.
        rizzdaw_rune::design::set_accent_override(layout.accent);
        let style = session::style_for_direction(layout.theme);
        let clip = usize::from(
            song.doc()
                .tracks()
                .first()
                .is_some_and(|t| t.clips().len() > 1),
        );
        let anchor = song
            .doc()
            .tracks()
            .first()
            .and_then(|t| t.clips().get(clip))
            .map_or(0, |c| c.start().get());
        // Interface density (UI zoom): a launch-time RIZZ_UI_ZOOM override when
        // present, else the persisted preference, else the standard density.
        let ui_zoom = std::env::var("RIZZ_UI_ZOOM")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|k| k.is_finite() && *k > 0.0)
            .or(layout.ui_zoom)
            .map_or(1.0, |k| k.clamp(0.5, 2.5));
        let mut s = Self {
            dock: Default::default(),
            paths,
            link: Default::default(),
            ideas: Default::default(),
            takes: Default::default(),
            settings: Default::default(),
            tracks: Default::default(),
            plugins: Default::default(),
            record: Default::default(),
            midiin: Default::default(),
            automation: Default::default(),
            automation_copy: None,
            bounce: Default::default(),
            comp: Default::default(),
            relink: Default::default(),
            collect: Default::default(),
            stretch: Default::default(),
            browser,
            sampler: Default::default(),
            timeline: Default::default(),
            recent: Default::default(),
            performance_take: Default::default(),
            routing: Default::default(),
            commands: Default::default(),
            menus: Default::default(),
            target: None,
            saving: None,
            notes: Default::default(),
            drums: Default::default(),
            recovery: Default::default(),
            session_id: rizz_core::ProjectId::new(),
            project_path: Default::default(),
            edit: Default::default(),
            output: Default::default(),
            mix: Default::default(),
            fx: Default::default(),
            forge: Default::default(),
            typing: Default::default(),
            #[cfg(feature = "manifold-experimental")]
            native: Default::default(),
            page: Page::Arrange,
            prompt: None,
            ui_zoom,
            allow_close: false,
            frame: None,
            song,
            anchor,
            style,
            track: 0,
            clip,
            first: 0,
            visible_rows: Cell::new(1),
            lane_height: Default::default(),
            scroll_remainder: 0.,
            left: 0.,
            zoom: 1,
            layout,
            bottom_tab_cursor: None,
            bottom_float_cursor: false,
            #[cfg(feature = "workspace-experimental")]
            workspace: Default::default(),
            #[cfg(feature = "workspace-experimental")]
            audio_panel: Default::default(),
            #[cfg(feature = "workspace-experimental")]
            discovery: Default::default(),
            #[cfg(feature = "workspace-experimental")]
            float_group: Default::default(),
            #[cfg(feature = "workspace-experimental")]
            eq_panel: Default::default(),
            #[cfg(feature = "workspace-experimental")]
            grain_panel: Default::default(),
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            pattern_panel: Default::default(),
            float_handles: std::collections::HashMap::new(),
            fit: fit::State::default(),
            cursor: Live::new([0., 0.]),
            readout: LiveText::new("001.1    /    – dB"),
            beat_marker: Live::new([0., 0.]),
            beat_spacing: Cell::new(0.),
            viewport: Cell::default(),
            playing: false,
            position: 0,
            stopped_seek: None,
            follow: true,
            master: std::array::from_fn(|_| Live::new([-512., 0.])),
            lane_meters: Default::default(),
            meter_width: Cell::default(),
            lost: false,
            null,
            null_explicit: false,
            pending: 0,
            notice: String::new(),
            welcome: None,
            pending_template: None,
            tour: None,
            last_title: String::new(),
        };
        // Adopt the opened file as the save target at every entry point —
        // startup, CLI and session opens alike — so open, edit, Ctrl+S saves
        // in place. Adoption verifies the bytes and fails closed for
        // interchange input, read-only files, aliases and recovery artifacts,
        // which keep the explicit Save As flow.
        s.target = if adoptable_source(s.song.ctl.source()) {
            rizzdaw_rune::controller::save::SaveTarget::adopt(&s.song.ctl).ok()
        } else {
            None
        };
        // The settings panel's pending selection starts from the remembered
        // output, so the panel reflects reality before the first Refresh.
        s.settings.seed_request(&s.layout);
        #[cfg(all(feature = "workspace-experimental", not(test)))]
        workspace::restore_startup(&mut s);
        // First-launch guidance: the silent driver otherwise surfaces only as
        // a cryptic footer token. Device loss mid-session has its own notice.
        if s.null && s.notice.is_empty() {
            s.notice = SILENT_NOTICE.into();
        }
        s
    }

    fn run(&mut self, cmd: impl FnOnce(&mut Controller) -> anyhow::Result<()>) {
        // The direct instrument take owns its original document revision.
        // Even an Undo back to the same snapshot would invalidate Keep.
        if self.performance_take.active() {
            self.notice = "Keep or discard the MIDI take before editing the project".into();
            return;
        }
        self.run_controller(cmd);
    }

    // Only transport and the validated take commit may bypass the edit guard.
    fn run_controller(&mut self, cmd: impl FnOnce(&mut Controller) -> anyhow::Result<()>) {
        mix::cancel_gestures(self);
        self.link.local();
        let lane_before = self.track;
        let before = self.song.doc().clone();
        #[cfg(feature = "manifold-experimental")]
        let revision = self.song.ctl.document_revision();
        self.notice = cmd(&mut self.song.ctl)
            .err()
            .map_or_else(String::new, |e| e.to_string());
        self.pending = 6;
        if !std::sync::Arc::ptr_eq(&before, self.song.doc()) {
            #[cfg(feature = "manifold-experimental")]
            native_part::retain_unmodified_owner(self, &before, revision);
            let was = before.tracks();
            let now = self.song.doc().tracks();
            if was.len() != now.len()
                || was.iter().zip(now).any(|(a, b)| {
                    a.id() != b.id()
                        || a.clips().len() != b.clips().len()
                        || (a.clips().as_ptr() != b.clips().as_ptr()
                            && a.clips().iter().zip(b.clips()).any(|(a, b)| {
                                (a.id(), a.start(), a.end(), a.media(), a.passthrough())
                                    != (b.id(), b.start(), b.end(), b.media(), b.passthrough())
                            }))
                })
            {
                let previous = was.get(self.track);
                let id = previous
                    .and_then(|t| t.clips().get(self.clip))
                    .map(|c| c.id());
                // Separating an unrelated MIDI clip repairs the native part.
                // Redo must keep its editor selected, just like the original
                // repair. Identify the new destination by structure, not name.
                #[cfg(not(feature = "manifold-experimental"))]
                let separating = false;
                #[cfg(feature = "manifold-experimental")]
                let separating = previous.is_some_and(|source| {
                    now.len() == was.len() + 1
                        && source.clips().len() == 1
                        && typing::native_candidate(source)
                        && now.get(self.track).is_some_and(|repaired| {
                            repaired.id() == source.id() && repaired.clips().is_empty()
                        })
                        && now.last().is_some_and(|added| {
                            before.track(added.id()).is_none() && added.clips() == source.clips()
                        })
                });
                // Other moves follow the clip across tracks, including undo/redo.
                if let Some((lane, index)) = id.filter(|_| !separating).and_then(|id| {
                    now.iter().enumerate().find_map(|(lane, t)| {
                        t.clips()
                            .iter()
                            .position(|c| c.id() == id)
                            .map(|i| (lane, i))
                    })
                }) {
                    self.track = lane;
                    self.clip = index;
                } else {
                    self.track = now
                        .iter()
                        .position(|t| previous.is_some_and(|a| a.id() == t.id()))
                        .unwrap_or(self.track.min(now.len().saturating_sub(1)));
                    self.clip = now
                        .get(self.track)
                        .map_or(0, |t| self.clip.min(t.clips().len().saturating_sub(1)));
                }
                self.song.reindex();
                self.edit.group.clear();
                self.left = self
                    .left
                    .min(self.song.end - self.song.end / self.zoom as f32);
                if !self.song.doc().tracks().is_empty() {
                    self.select_clip(self.track, self.clip);
                }
                self.scroll(0);
                if self.track != lane_before {
                    // Undo/redo and reorder re-anchor the selection by track
                    // identity; when it lands on a lane outside the fold the
                    // header would vanish while the inspector still shows it.
                    self.reveal_track();
                }
            }
        }
    }

    fn seek(&mut self, tick: i64) {
        self.run_controller(|ctl| ctl.seek(tick));
        if self.notice.is_empty() && (!self.playing || self.stopped_seek.is_some()) {
            self.project_stopped_seek(tick);
        }
    }

    fn project_stopped_seek(&mut self, tick: i64) {
        self.stopped_seek = Some(tick);
        self.position = tick;
        self.cursor_position();
    }

    fn stop_at(&mut self, tick: i64) {
        let mut stopped = false;
        self.run_controller(|c| {
            c.stop()?;
            stopped = true;
            c.seek(tick)
        });
        #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
        self.clear_grain_gate();
        if self.notice.is_empty() {
            self.project_stopped_seek(tick);
        } else if stopped {
            // Stop was accepted but the following seek failed: let the
            // engine report where it rewound instead of projecting a target.
            self.stopped_seek = None;
        }
    }

    fn toggle(&mut self) {
        if self.playing {
            // Stop alone rewinds to the play start. Pause at the displayed tick.
            self.stop_at(self.position);
        } else {
            self.run(Controller::play);
        }
    }

    fn stop_from_ui(&mut self, tx: &mut Tx, cutoff: std::time::Instant) {
        let review = self.performance_take.recording().then(|| {
            performance_take::finish_input_at(self, tx, cutoff);
            std::mem::take(&mut self.notice)
        });
        self.stop_transport();
        if let Some(review) = review {
            if self.notice.is_empty() {
                self.notice = review;
            } else {
                self.notice.push_str(&format!(" · {review}"));
            }
        }
    }

    fn stop_transport(&mut self) {
        sampler::stop(self);
        typing::cancel(self);
        self.stop_at(0);
        browser::stop_preview(self);
        forge::stop_audition(self);
        takes::revoke_preview(self);
    }

    fn play_stop(&mut self) {
        sampler::stop(self);
        if self.playing {
            typing::cancel(self);
            self.run_controller(Controller::stop);
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            self.clear_grain_gate();
            if self.notice.is_empty() {
                self.stopped_seek = None;
            }
        } else {
            self.run(Controller::play);
        }
    }

    fn edit_selected(&mut self) {
        let page = match self.selected() {
            Some(clip) if Controller::midi_grid(clip).is_ok() => Page::Notes,
            Some(clip) if self.song.ctl.drum_rack(clip.id()).is_ok() => Page::Drums,
            _ => Page::Edit,
        };
        self.switch(page);
    }

    fn toggle_browser(&mut self, tx: &mut Tx) {
        if self.page == Page::Browser {
            self.switch(Page::Arrange);
            return;
        }
        self.layout.browser_open = !self.layout.browser_open;
        self.layout.mark();
        if self.layout.browser_open && self.page != Page::Arrange {
            self.switch(Page::Arrange);
        }
        if self.layout.browser_open && !self.layout.float_browser && self.page == Page::Arrange {
            tx.focus_when_shown("browser-search", true);
        }
    }

    fn bottom_tab_visible(&self, tab: layout::BottomTab) -> bool {
        self.page == Page::Arrange
            && !timeline_tools::mounted(self)
            && self.layout.bottom_open
            && self.layout.bottom_tab == tab
    }

    fn automation_visible(&self) -> bool {
        #[cfg(feature = "workspace-experimental")]
        if workspace::mounted(self, workspace::Panel::Automation) {
            return true;
        }
        self.page == Page::Automation
    }

    fn forge_docked(&self) -> bool {
        #[cfg(feature = "workspace-experimental")]
        if workspace::mounted(self, workspace::Panel::Forge) {
            return true;
        }
        self.bottom_tab_visible(layout::BottomTab::Devices) && !float::Panel::Devices.floated(self)
    }

    fn select_clip(&mut self, track: usize, clip: usize) {
        if (track, clip) != (self.track, self.clip) {
            self.edit.rename_entry = None;
            self.edit.fade_entry = None;
        }
        if track != self.track {
            typing::cancel(self);
            self.plugins.interrupt();
            #[cfg(feature = "workspace-experimental")]
            discovery::interrupt(self);
        }
        self.edit.group.clear();
        if let Some(c) = self.song.doc().tracks()[track].clips().get(clip) {
            self.anchor = c.start().get();
            self.track = track;
            self.clip = clip;
            let len = self.song.end / self.zoom as f32;
            if (self.anchor as f32) < self.left || self.anchor as f32 >= self.left + len {
                self.left = (self.anchor as f32 - 0.28 * len).clamp(0., self.song.end - len);
            }
        }
    }

    fn scroll(&mut self, rows: isize) {
        let max = self
            .song
            .doc()
            .tracks()
            .len()
            .saturating_sub(self.visible_rows.get());
        self.first = self.first.min(max).saturating_add_signed(rows).min(max);
    }

    /// Minimal vertical reveal of the selected track: scroll only as far as
    /// needed to keep its header inside the fold, clamped to the scrollable
    /// range. Selection-follow in run() and every explicit selection change
    /// share this so the header and the inspector never disagree about which
    /// track is visible.
    fn reveal_track(&mut self) {
        let max = self
            .song
            .doc()
            .tracks()
            .len()
            .saturating_sub(self.visible_rows.get());
        self.first = self
            .first
            .min(self.track)
            .max((self.track + 1).saturating_sub(self.visible_rows.get()))
            .min(max);
    }

    fn zoom_at(&mut self, inward: bool, fraction: Option<f32>) {
        let old = self.song.end / self.zoom as f32;
        let anchor = fraction.map_or(self.anchor as f32, |f| self.left + old * f);
        self.zoom = if inward {
            (self.zoom * 2).min(256)
        } else {
            (self.zoom / 2).max(1)
        };
        let len = self.song.end / self.zoom as f32;
        self.left = (anchor - len * fraction.unwrap_or(0.28)).clamp(0., self.song.end - len);
    }

    /// A vertical move keeps musical time even across gaps and empty returns.
    fn select_track(&mut self, track: usize) {
        if track != self.track {
            typing::cancel(self);
            #[cfg(feature = "workspace-experimental")]
            discovery::interrupt(self);
            self.automation.cancel_range();
        }
        self.edit.group.clear();
        self.track = track;
        self.clip = self.song.doc().tracks()[track]
            .clips()
            .iter()
            .enumerate()
            .min_by_key(|(_, c)| {
                let start = c.start().get();
                let end = c.end().get();
                (
                    self.anchor.abs_diff(self.anchor.clamp(start, end - 1)),
                    self.anchor.abs_diff(start),
                )
            })
            .map_or(0, |(i, _)| i);
    }

    fn save(&mut self) {
        self.notice = match self.song.ctl.save_copy() {
            Ok(path) => format!(
                "Saved  {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            Err(e) => e.to_string(),
        };
    }

    /// Page-style playhead follow: when the playhead leaves the visible
    /// arrangement window during playback, re-anchor the scroll so it sits
    /// just inside the left edge. Continuous scrubbing every frame is
    /// visually noisy; paging matches what most DAWs ship as default. The
    /// arrangement zone is always visible in the unified window, so this
    /// applies on every page.
    fn follow_tick(&mut self, tx: &mut Tx) {
        let (left, ppt, width) = self.viewport.get();
        if ppt <= 0. || width <= 0. {
            return;
        }
        let span = width / ppt;
        let pos = self.position as f32;
        if pos < left || pos >= left + span {
            self.left = (pos - span * 0.12).max(0.);
            tx.instant();
        }
    }

    fn sync_beat_marker(&self) {
        let beat = (self.position.max(0) / rizz_core::PPQ) % 4;
        self.beat_marker
            .set([beat as f32 * self.beat_spacing.get(), 0.]);
    }

    fn cursor_position(&self) {
        self.sync_beat_marker();
        #[cfg(feature = "workspace-experimental")]
        if workspace::mounted(self, workspace::Panel::Notes)
            || self.page == Page::Notes
            || self.layout.float_editor
            || (!workspace::active(self) && self.bottom_tab_visible(layout::BottomTab::Editor))
        {
            notes::sync_playhead(self);
        }
        let (left, ppt, width) = self.viewport.get();
        let x = (self.position as f32 - left) * ppt;
        self.cursor
            .set([if x >= 0. && x < width { x } else { -10000. }, 0.]);
    }
}

fn poll(s: &mut Studio, _: f64, tx: &mut Tx) -> bool {
    let mut finished = s.poll_save();
    // The window title carries the project name and an unsaved-changes dot,
    // the way musicians expect from every document-based application.
    let stem = s
        .song
        .ctl
        .source()
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .trim_end_matches(".rizz")
        .to_string();
    let name = if stem.is_empty() {
        "Untitled".to_string()
    } else {
        stem
    };
    let dirty = s.song.ctl.undo_stack().is_dirty() || s.song.ctl.plugin_changes_pending();
    let title = if s.welcome.is_some() {
        "RizzDAW".to_string()
    } else if s.saving.is_some() {
        format!("{name} — Saving… — RizzDAW")
    } else if dirty {
        format!("{name} • — RizzDAW")
    } else {
        format!("{name} — RizzDAW")
    };
    if title != s.last_title {
        s.last_title = title.clone();
        tx.set_title(title);
    }
    finished |= output::poll(s, tx);
    finished |= fx::exact::poll(s, tx);
    finished |= link::poll(s, tx);
    finished |= takes::poll(s);
    finished |= plugins::poll(s, tx);
    finished |= record::poll(s, tx);
    #[cfg(feature = "workspace-experimental")]
    {
        finished |= record::timing_poll(s, tx);
    }
    finished |= forge::poll(s, tx);
    #[cfg(feature = "workspace-experimental")]
    {
        finished |= workspace::sync(s, tx);
    }
    #[cfg(feature = "manifold-experimental")]
    {
        finished |= native_part::poll(s, tx);
    }
    // Drain MIDI releases before installing a cold monitor and replaying
    // its surviving attacks, after revalidating the editor session.
    finished |= midiin::poll(s, tx);
    finished |= typing::poll(s, tx);
    finished |= recent_actions::poll(s, tx);
    finished |= performance_take::poll(s, tx);
    if !cfg!(test) {
        float::restore_floats(s, tx);
    }
    if (s.page == Page::Mixer || s.bottom_tab_visible(layout::BottomTab::Mixer))
        && !s.layout.float_mixer
    {
        finished |= mix::poll(s, tx);
    }
    if !s.layout.float_browser {
        finished |= browser::poll(s, tx);
    }
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    {
        finished |= grain_panel::poll_background(s, tx);
    }
    if s.layout.dirty {
        let dir = s.paths.local.clone();
        s.layout.save(&dir);
    }
    if s.welcome.is_some() && welcome::poll(s) {
        // The welcome subtree is memoized: scan/peek results that land after
        // the first frame never repaint unless the memos are evicted. Recovery
        // cards and metadata rows both depend on this invalidation.
        tx.invalidate_memos_by_prefix("welcome-screen");
        finished = true;
    }
    // The Welcome scan covers recent sources independently of the current
    // document. Harvest it even when transport and input are idle.
    if s.welcome.as_ref().is_some_and(|w| !w.idle()) {
        tx.wake_after(std::time::Duration::from_millis(150));
    }
    // Offers and failures belong to Recovery, not the foreground notice
    // shared by Save and Output. Repaint on error and on successful retry.
    let had_failure = s.recovery.failure().is_some();
    finished |= s.recovery.tick_result(&s.song.ctl).unwrap_or(true);
    finished |= had_failure && s.recovery.failure().is_none();
    if let Some(delay) = s.recovery.next_wake() {
        tx.wake_after(delay);
    }
    // Validate the editor before MIDI as usual, but only drain its independent
    // preview after this frame's single transport snapshot can veto playback.
    let info = (!s.lost).then(|| s.song.ctl.telemetry());
    let allowed = preview_allowed(s)
        && info
            .as_ref()
            .is_some_and(|t| !t.null_audio && !t.device_lost && !t.status.fault_reset);
    timeline_tools::retire_hidden(s);
    finished |= browser::commit_preview(s, tx, allowed);
    finished |= takes::commit_preview(s, allowed);
    // Sampler checks its own surface, selection and snapshot at publication.
    finished |= sampler::commit_preview(s, tx, allowed);
    finished |= forge::poll_audition_redraw(s, tx, info.as_ref());
    match info {
        Some(info) => publish_transport(s, info, finished, tx),
        None => finished,
    }
}

// Independent default-device previews must follow published transport loss.
fn preview_allowed(s: &Studio) -> bool {
    !s.null && !s.null_explicit && !s.lost
}

fn revoke_previews(s: &mut Studio) {
    sampler::stop(s);
    forge::revoke_output(s);
    browser::stop_preview(s);
    takes::revoke_preview(s);
}

fn publish_transport(
    s: &mut Studio,
    info: rizzdaw_rune::controller::Telemetry,
    mut finished: bool,
    tx: &mut Tx,
) -> bool {
    mix::measure(s, Some(&info));
    s.lane_meters.publish(&info);
    if info.device_lost || info.status.fault_reset {
        revoke_previews(s);
        typing::cancel(s);
        automation::cancel(s);
        s.frame = None;
        s.stopped_seek = None;
        s.lost = true;
        s.playing = false;
        s.notice = "Audio unavailable · Settings → Retry output or use the silent driver".into();
        for side in &s.master {
            side.set([-512., 0.]);
        }
        return true;
    }
    let was = s.playing;
    s.playing = info.status.playing;
    // A stale playing edge or a drained Stop still fading isn't a new Play.
    // Conversely a resumed Play need not have an intervening stopped frame.
    let (revision, play) = s.song.ctl.requested_transport();
    // Under retirement pressure a drained Play can outlive the old fade.
    // Keep the projection and poll even at silent idle until it applies.
    let awaiting = info.transport_revision != revision || info.transport_deferred;
    if !awaiting && play && s.playing {
        s.stopped_seek = None;
    }
    // Resolve the footer's unknown transport once at boot or after a driver
    // change, even if the first valid snapshot takes the stopped idle path.
    finished |= s.frame.is_none();
    // The Record header reads the acknowledged device position, not the
    // optimistic editor cursor. A stopped seek can arrive after pending drains.
    // Publish this last change even on the idle path; don't redraw on silence.
    #[cfg(feature = "workspace-experimental")]
    if s.page == Page::Record {
        finished |= s.frame.as_ref().is_none_or(|old| {
            old.status.position_samples != info.status.position_samples
                || old.status.sample_rate != info.status.sample_rate
        });
    }
    // A prepared keybed monitor can sound at any moment independent of the
    // transport: its measured peaks belong on the track and master meters
    // even while stopped, so telemetry publication must not idle out.
    let monitoring = forge::monitor_live(s);
    // Six quick polls are a redraw budget, not a callback deadline. Even
    // two stopped frames may straddle an entire Play/Stop or a late rewind.
    let position = s.stopped_seek.unwrap_or(info.position_ticks);
    let moved = position != s.position;
    if !was && !s.playing && s.pending == 0 && !s.automation.active() && !monitoring && !moved {
        // Even at idle the running engine measures silence: publish it, or
        // strips would read a healthy engine as unavailable measurement.
        s.frame = Some(info);
        if awaiting {
            tx.wake_after(std::time::Duration::from_millis(24));
        } else if !s.null {
            tx.wake_after(std::time::Duration::from_millis(550));
        }
        return finished;
    }
    s.position = position;
    finished |= moved && !s.playing;
    finished |= automation::poll(s, tx);
    // Page-style playhead follow: when the playhead leaves the visible
    // arrangement window during playback, re-anchor the scroll so it sits
    // just inside the left edge. Continuous scrubbing every frame is
    // visually noisy; paging matches what most DAWs ship as default.
    if s.playing && s.follow {
        s.follow_tick(tx);
    }
    s.cursor_position();
    let beat = s.position / rizz_core::PPQ;
    let levels = info.master.map_or([0., 0.], |m| [m.peak_l, m.peak_r]);
    for (binding, amp) in s.master.iter().zip(levels) {
        let fraction = ((20. * amp.max(0.001).log10() + 60.) / 60.).clamp(0., 1.);
        binding.set([(fraction - 1.) * s.meter_width.get(), 0.]);
    }
    let peak = levels[0].max(levels[1]);
    let level = if peak > 0.00001 {
        format!("{:.1}", 20. * peak.log10())
    } else {
        "–".to_string()
    };
    s.readout.set(format!(
        "{:03}.{}    /    {} dB",
        beat / 4 + 1,
        beat % 4 + 1,
        level
    ));
    s.pending = s.pending.saturating_sub(1);
    s.frame = Some(info);
    if s.playing || s.pending > 0 || monitoring || awaiting {
        tx.wake_after(std::time::Duration::from_millis(
            if s.page == Page::Mixer
                || (s.bottom_tab_visible(layout::BottomTab::Mixer) && !s.layout.float_mixer)
            {
                16
            } else {
                24
            },
        ));
    } else if !s.null {
        tx.wake_after(std::time::Duration::from_millis(550));
    }
    // Strip-meter ballistics advance inside the view build, so any surface
    // showing mixer meters must keep repainting while transport runs. The
    // full-page console already repaints unconditionally; the docked bottom
    // mixer on the arrange page needs the same treatment or its meters freeze
    // mid-playback. Floated mixers wake themselves (see float::mixer_poll).
    let docked_mixer_playing = (s.playing || s.pending > 0 || monitoring)
        && s.bottom_tab_visible(layout::BottomTab::Mixer)
        && !s.layout.float_mixer;
    finished
        || was != s.playing
        || docked_mixer_playing
        || matches!(s.page, Page::Mixer | Page::Settings)
}

#[test]
fn deferred_resume_keeps_projection_and_silent_wake_until_applied() -> anyhow::Result<()> {
    use rizzdaw_rune::controller::Telemetry;

    fn frame(revision: u64, playing: bool, deferred: bool, tick: i64) -> Telemetry {
        let mut info = Telemetry {
            transport_revision: revision,
            transport_deferred: deferred,
            position_ticks: tick,
            null_audio: true,
            ..Default::default()
        };
        info.status.playing = playing;
        info.status.position_samples = tick * 25;
        info
    }

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(Score::load(&path, true)?);
    let mut tx = Tx::default();
    s.run(Controller::play);
    let start = s.song.ctl.requested_transport().0;
    publish_transport(&mut s, frame(start, true, false, 960), false, &mut tx);
    s.stop_at(2);
    s.run(Controller::play);
    let revision = start + 3;
    assert_eq!(s.song.ctl.requested_transport(), (revision, true));
    publish_transport(&mut s, frame(revision, true, true, 963), false, &mut tx);
    assert_eq!((s.position, s.stopped_seek), (2, Some(2)));

    // No view timers: only the transport poll can schedule the next wake.
    let mut rt = rune::Runtime::new(s, |_, _| el(), (100., 100.), rune::Env::new(true, 1.));
    rt.poll = Some(|s, _, tx| {
        let revision = s.song.ctl.requested_transport().0;
        publish_transport(s, frame(revision, false, true, 2), false, tx)
    });
    for _ in 0..8 {
        rt.frame(0.032);
    }
    assert!(rt.state.null && !rt.state.playing && rt.state.pending == 0);
    assert_eq!(rt.state.stopped_seek, Some(2));
    assert!(
        rt.next_wake()
            .is_some_and(|d| d <= std::time::Duration::from_millis(24))
    );
    let applied = frame(revision, true, false, 3);
    publish_transport(&mut rt.state, applied, false, &mut tx);
    assert_eq!((rt.state.position, rt.state.stopped_seek), (3, None));
    Ok(())
}

#[test]
fn late_halt_and_stale_play_edges_preserve_the_right_cursor() -> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(Score::load(&path, true)?);
    let mut tx = Tx::default();
    let frame = |revision, playing, tick: i64| {
        let mut t = rizzdaw_rune::controller::Telemetry::default();
        t.status.playing = playing;
        t.status.position_samples = tick * 25;
        t.position_ticks = tick;
        t.transport_revision = revision;
        t
    };
    // Direct calls represent separate fresh actions, not repeated keydown.
    s.seek(960);
    s.play_stop();
    let first = s.song.ctl.requested_transport();
    assert!(first.1 && !s.playing);
    // Existing Space policy: before a playing frame reaches Studio the
    // next fresh action queues Play again. Check acceptance independently.
    s.play_stop();
    let (start, play) = s.song.ctl.requested_transport();
    assert_eq!((start, play), (first.0 + 1, true));
    publish_transport(&mut s, frame(start, true, 1200), false, &mut tx);
    assert_eq!((s.stopped_seek, s.position), (None, 1200));
    s.play_stop();
    assert_eq!(s.song.ctl.requested_transport(), (start + 1, false));
    for _ in 0..6 {
        publish_transport(&mut s, frame(start, true, 1200), false, &mut tx);
    }
    assert_eq!(s.pending, 0);
    // Even if Studio was already stopped at the old position, the idle
    // path must still reconcile the actual rewind and request a redraw.
    publish_transport(&mut s, frame(start, false, 1200), false, &mut tx);
    assert!(publish_transport(
        &mut s,
        frame(start + 1, false, 960),
        false,
        &mut tx,
    ));
    assert_eq!(s.position, 960);
    assert_eq!(s.frame.as_ref().unwrap().status.position_samples, 24_000);

    for tick in [3840, 960, 3840, -1] {
        s.seek(tick);
    }
    assert!(!s.notice.is_empty());
    s.toggle();
    let (resume, play) = s.song.ctl.requested_transport();
    assert_eq!((resume, play), (start + 5, true));
    publish_transport(&mut s, frame(start, true, 1200), false, &mut tx);
    assert_eq!((s.position, s.stopped_seek), (3840, Some(3840)));
    publish_transport(&mut s, frame(resume, true, 4100), false, &mut tx);
    assert_eq!((s.position, s.stopped_seek), (4100, None));
    s.toggle();
    assert_eq!(s.song.ctl.requested_transport(), (resume + 2, false));
    publish_transport(&mut s, frame(resume + 2, true, 4200), false, &mut tx);
    assert_eq!((s.position, s.stopped_seek), (4100, Some(4100)));
    Ok(())
}

/// Zone reflow spring: panel opens/closes and layout reflows ease over ~0.3s
/// with no bounce. Splitter drags and zoom/scroll changes force `tx.instant()`
/// commits, so direct manipulation stays 1:1 while programmatic zone changes
/// (toggles, tab switches, restore) animate.
fn zone_spring() -> rune::Spring {
    rune::Spring::new(0.28, 0.0)
}

/// Presentation only. Never drain meters or infer playback from a pending command.
struct PlaybackStatus<'a> {
    frame: Option<&'a rizzdaw_rune::controller::Telemetry>,
    output_detail: &'a str,
    compact: &'static str,
    transport: &'static str,
    mix: &'static str,
}

impl Studio {
    fn playback_status(&self) -> PlaybackStatus<'_> {
        let lost = self.lost
            || self
                .frame
                .as_ref()
                .is_some_and(|f| f.device_lost || f.status.fault_reset);
        let frame = self.frame.as_ref().filter(|_| !lost);
        let (output_detail, compact) = if lost {
            ("Unavailable · Settings → Retry output", "Output lost")
        } else if frame.map_or(self.null, |f| f.null_audio) {
            ("Silent driver · Settings → Retry output", "Output off")
        } else {
            let name = self.song.ctl.output_name();
            (name, "Audio out")
        };
        let transport = match frame {
            None => "Unknown",
            Some(f) if f.status.playing => "Playing",
            Some(_) => "Stopped",
        };
        // A solo can keep routed sources and keys open. Only the submitted
        // gate tells us about exclusion; even an open gate says nothing about level.
        let mix = match self.song.doc().tracks().get(self.track) {
            None => "No track selected",
            Some(t) if t.mute() && t.solo() => "Muted · Solo on",
            Some(t) if t.mute() => "Muted",
            Some(t) if t.solo() => "Solo on",
            Some(t) => match self.song.ctl.track_gate_open(t.id()) {
                Some(false) => "Excluded by solo",
                Some(true) => "Gate open",
                None => "Gate unknown",
            },
        };
        PlaybackStatus {
            frame,
            output_detail,
            compact,
            transport,
            mix,
        }
    }
}

fn view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    cx.zoom(s.ui_zoom);
    if s.settings.reduced {
        cx.reduced_motion(true);
    }
    let (w, h) = cx.window_size();
    cx.help_look(s.direction().tokens().help_look());
    let palette = Palette::new(s.style, w, h, cx.env().scale);
    if s.welcome.is_some() {
        let tree = welcome::view(s, &palette, w, h, cx).on_key_preview(|s: &mut Studio, ev, tx| {
            if ev.key == rune::Key::Escape {
                s.welcome = None;
                tx.instant();
                return true;
            }
            false
        });
        return session::project_overlay(s, &palette, w, h, tree);
    }
    let scale = palette.scale;
    let top = 124.0 * scale;
    let footer = 27.0 * scale;
    let home = s.page == Page::Arrange;
    let avail = (h - top - footer).max(1.0);
    let bottom = if s.page == Page::Edit {
        164. * scale
    } else if home && s.layout.bottom_open {
        s.layout.bottom_height(scale, avail)
    } else {
        0.0
    };
    let browser_w = if home && s.layout.browser_open && !s.layout.float_browser {
        s.layout.browser_width(scale, w)
    } else {
        0.0
    };
    let song = &s.song;
    let mut tree = el()
        .key("studio")
        .w_full()
        .h_full()
        .fill(palette.bg)
        // Most studio controls set only hover visuals, not curves. Give the whole
        // main window the same quick tween the arrangement controls use instead
        // of letting those stragglers fall back to instant hover flips.
        .hover_motion_within(hover_enter(), hover_exit())
        // WI-BLUR-81: menu dismissal on deactivation must not request OS
        // focus. The app-level hook separately releases live keyboard input.
        .on_window_focus(|s: &mut Studio, focused, tx| {
            if !focused {
                #[cfg(feature = "workspace-experimental")]
                workspace::interrupt(s);
                let editing = s.edit.rename_entry.take().is_some();
                let fading = s.edit.cancel_fade(false);
                if s.edit.context.is_open() {
                    edit::ctxmenu::close(s);
                    tx.instant();
                } else if editing || fading {
                    tx.instant();
                }
            }
        })
        .on_drop_files(|s: &mut Studio, paths, tx| {
            if s.prompt.is_none()
                && s.forge.replace.is_none()
                && !s.commands.is_open()
                && !s.link.open
                && !s.dock.modal()
                && !s.collect.reviewing()
                && !s.automation.active()
                && let [path] = paths
            {
                if path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("rizz") || ext.eq_ignore_ascii_case("json")
                }) {
                    s.request(Transition::Open(path.clone()), tx);
                } else {
                    s.import(path);
                }
            }
        })
        .on_key_preview(|s: &mut Studio, ev, tx| {
            s.link.local();
            if !local_keyboard(s, tx) && ev.key == rune::Key::Command('d') && ev.mods.alt {
                link::disconnect(s);
                return true;
            }
            if ev.key == rune::Key::Escape {
                #[cfg(feature = "workspace-experimental")]
                if workspace::catalogue_escape(s, tx) {
                    return true;
                }
                if s.dock.modal() {
                    s.dock.close_modal();
                    return true;
                }
                if s.edit.tempo_entry.take().is_some() {
                    tx.focus("tempo", true);
                    tx.instant();
                    return true;
                }
                if fx::exact::escape(s, tx) {
                    return true;
                }
                if fx::dragging_parameter(s) || forge::dragging_parameter(s) {
                    tx.cancel_pointer();
                    tx.instant();
                    return true;
                }
                if forge::cancel_entry(s, tx) {
                    // An open exact-entry box is the innermost transient: Escape
                    // cancels the entry, not the page or the draft session.
                    tx.instant();
                    return true;
                }
                #[cfg(feature = "workspace-experimental")]
                if fx::multiband_escape(s, tx) {
                    return true;
                }
                if s.link.open {
                    link::close(s);
                    return true;
                }
                if s.commands.is_open() {
                    s.commands.close();
                    return true;
                }
                if s.menus.is_open() {
                    menus::dismiss(s, tx, true);
                    return true;
                }
                if s.prompt.take().is_some() {
                    return true;
                }
                if s.page == Page::Output && output::cancel_path(s) {
                    tx.instant();
                    return true;
                }
                if mix::cancel_exact_entry(s, tx) {
                    return true;
                }
                if s.tour.is_some() {
                    tour::dismiss(s);
                    return true;
                }
                #[cfg(feature = "workspace-experimental")]
                if workspace::mounted(s, workspace::Panel::Precision)
                    && forge::precision::escape(s, tx)
                {
                    return true;
                }
                if notes::dismiss_entry(s, tx) {
                    return true;
                }
                if fx::library_escape(s, tx) {
                    return true;
                }
                // Keep the range ahead of the workspace navigator and drag in
                // every feature set.
                if automation::range::escape(s, tx) {
                    return true;
                }
                #[cfg(feature = "workspace-experimental")]
                if automation::navigator_escape(s, tx) {
                    return true;
                }
                #[cfg(feature = "workspace-experimental")]
                if workspace::mounted(s, workspace::Panel::Grains)
                    && grain_panel::dismiss_replacement(s, tx)
                {
                    return true;
                }
                #[cfg(feature = "workspace-experimental")]
                if !tx.text_focused() && workspace::escape(s, tx) {
                    return true;
                }
                if tx.focus_within("inspector-fade-editor") && s.edit.cancel_fade(false) {
                    tx.focus("arrangement", true);
                    tx.instant();
                    return true;
                }
                s.switch(Page::Arrange);
                tx.focus("arrangement", true);
                return true;
            }
            false
        });
    tree = tree.child(palette.header(s, w));
    #[cfg(feature = "workspace-experimental")]
    let maximized = workspace::maximized(s);
    #[cfg(not(feature = "workspace-experimental"))]
    let maximized = false;
    if maximized {
        tree = tree.child(bottom::view(s, cx, &palette, w, avail).absolute(0., top));
    } else if matches!(s.page, Page::Arrange | Page::Edit) {
        let strip = if home {
            timeline_tools::strip_height(s, scale)
        } else {
            0.
        };
        if home {
            tree = tree.child(timeline_tools::strip(s, &palette, w).absolute(0., top));
        }
        let top = top + strip;
        let avail = (avail - strip).max(1.);
        let bottom = if home && bottom > 0. {
            bottom::visible_height(s, scale, avail)
        } else {
            bottom
        };
        let arrange_h = (avail - bottom).max(1.0);
        if browser_w > 0.0 {
            tree = tree.child(
                browser::dock_view(s, &palette, browser_w, arrange_h)
                    .motion(zone_spring())
                    .absolute(0.0, top),
            );
        }
        tree = tree.child(
            palette
                .arrangement(s, w - browser_w, arrange_h)
                .motion(zone_spring())
                .absolute(browser_w, top),
        );
        if s.page == Page::Edit {
            tree = tree.child(edit::dock(s, &palette, w, bottom).absolute(0., h - bottom - footer));
        } else if bottom > 0.0 {
            let slot_y = h - bottom - footer;
            let panel = timeline_tools::panel(s, &palette, w, bottom)
                .unwrap_or_else(|| bottom::view(s, cx, &palette, w, bottom));
            tree = tree.child(panel.motion(zone_spring()).absolute(0., slot_y));
        }
        // Splitters render last: their hit strips overlap zone edges and must win picking.
        if browser_w > 0.0 {
            tree = tree.child(bottom::browser_splitter(
                &palette, browser_w, top, arrange_h, w,
            ));
        }
        if bottom > 0.0 && s.page != Page::Edit {
            tree = tree.child(bottom::splitter(&palette, w, h - bottom - footer, avail));
        }
    } else {
        let height = h - top - footer;
        #[cfg(feature = "manifold-experimental")]
        let native = native_part::view(s, cx, &palette, w, height);
        #[cfg(not(feature = "manifold-experimental"))]
        let native: Option<El> = None;
        #[cfg(feature = "workspace-experimental")]
        let native = native.or_else(|| {
            (s.page == Page::Output).then(|| output::view_with_cx(s, cx, &palette, w, height))
        });
        tree = tree.child(
            native
                .unwrap_or_else(|| session::page(s, &palette, w, height))
                .absolute(0., top),
        );
    }
    let footer_text = if let Some(failure) = s.recovery.failure() {
        if s.notice.is_empty() {
            failure.to_owned()
        } else {
            // Identify both even when a long path truncates the one-line
            // footer. Keep the complete messages in its label and help.
            format!("Recovery! · {}    /    {failure}", s.notice)
        }
    } else if s.output.busy() {
        "Rendering WAV snapshot…    /    You can keep editing".to_string()
    } else if !s.notice.is_empty() {
        s.notice.clone()
    } else if s.record.active() {
        "Take active  /  Record → Stop, then commit or cancel".into()
    } else if let Some(keys) = typing::status(s) {
        keys
    } else if s.recovery.candidate().is_some() {
        "Recovery snapshot available    /    File → Recover autosave".into()
    } else if s.song.ctl.offline_inserts() > 0 {
        format!(
            "{} offline inserts   /   Tools → Plugins to scan and activate",
            s.song.ctl.offline_inserts()
        )
    } else if s.edit.group.len() > 1 && matches!(s.page, Page::Edit | Page::Arrange) {
        format!(
            "{} clips selected    /    {}",
            s.edit.group.len(),
            commands::shortcut(
                "Ctrl+C  Copy     Ctrl+X  Cut     Ctrl+D  Duplicate     Delete     Click a clip to reset"
            )
        )
    } else if s.page != Page::Arrange {
        commands::shortcut("Ctrl+1  Arrange     Ctrl+2  Mixer     Ctrl+3  Devices     Ctrl+4  Edit     Esc  Return to arrangement").into_owned()
    } else {
        format!(
            "{} tracks   ·   {} clips       Arrows  Select      Enter  Seek      Space  Play / stop",
            song.doc().tracks().len(),
            song.clips
        )
    };
    // Preserve room for errors and hints. Manual project paths are available
    // on demand, with the same keyboard toolbar and modal return target.
    let show_status = w >= 420. * scale;
    let paths_fit = w >= 600. * scale;
    let expanded = paths_fit && s.project_path.show_paths;
    let toggle_x = w - if paths_fit { 96. } else { 10. } * scale;
    let path_x = toggle_x - if expanded { 224. } else { 0. } * scale;
    let status_x = path_x - if show_status { 158. } else { 0. } * scale;
    let footer_text_w = (status_x - 24. * scale).max(24. * scale);
    let mut footer_el = el()
        .absolute(0.0, h - footer)
        .size(w, footer)
        .fill(palette.panel)
        .child(
            palette
                .label(&footer_text, 12., 500., palette.dim)
                .key("footer-message")
                .label(footer_text.clone())
                .size(footer_text_w, 15. * scale)
                .truncate()
                .help_when_truncated(footer_text)
                .absolute(16. * scale, 6. * scale),
        );
    if show_status {
        let playback = s.playback_status();
        let link = s.link.label();
        let detail = format!(
            "Output: {}. Transport: {}. Selected track: {} (Mixer). {link}. F12: engine snapshot and peak levels.",
            playback.output_detail, playback.transport, playback.mix
        );
        let context = if s.saving.is_some() {
            "Saving…"
        } else if s.song.ctl.undo_stack().is_dirty() || s.song.ctl.plugin_changes_pending() {
            "Unsaved"
        } else if playback.frame.is_some() {
            playback.transport
        } else {
            ""
        };
        let ink = if s.lost
            || s.frame
                .as_ref()
                .is_some_and(|f| f.device_lost || f.status.fault_reset)
        {
            palette.tokens.danger
        } else if playback.frame.map_or(s.null, |f| f.null_audio) {
            palette.tokens.warning
        } else {
            palette.accent
        };
        footer_el = footer_el
            .child(
                palette
                    .label(playback.compact, 11.5, 650., ink)
                    .key("footer-status")
                    .role("status")
                    .label(detail.clone())
                    .help(detail.clone())
                    .size(78. * scale, 15. * scale)
                    .truncate()
                    .absolute(status_x, 7. * scale),
            )
            .child(
                palette
                    .label(context, 11.5, 650., palette.ink)
                    .key("footer-transport")
                    .help(detail)
                    .size(70. * scale, 15. * scale)
                    .truncate()
                    .absolute(status_x + 80. * scale, 7. * scale),
            );
    }
    if expanded {
        footer_el = footer_el.child(
            s.project_path
                .footer(&palette)
                .absolute(path_x, 2.5 * scale),
        );
    }
    if paths_fit {
        footer_el = footer_el.child(
            s.project_path
                .disclosure(&palette)
                .absolute(toggle_x, 2.5 * scale),
        );
    }
    tree = tree.child(footer_el);
    if s.link.open && s.prompt.is_none() && s.forge.replace.is_none() {
        tree = tree.child(link::view(s, &palette, w, h).absolute(0., 0.));
    }
    if s.dock.modal() && s.prompt.is_none() && s.forge.replace.is_none() {
        tree = tree.child(dock::overlay(s, &palette, w, h));
    }
    if s.commands.is_open() && s.prompt.is_none() && s.forge.replace.is_none() {
        tree = tree.child(commands::view(s, &palette, w, h));
    }
    if s.menus.is_open() && s.prompt.is_none() && !s.commands.is_open() && s.forge.replace.is_none()
    {
        tree = tree.child(menus::overlay(s, &palette, w, h));
    }
    if s.tour.is_some() && s.prompt.is_none() && s.forge.replace.is_none() {
        tree = tree.child(tour::view(s, &palette, w, h, cx).absolute(0., 0.));
    }
    if s.forge.replace.is_some() && s.prompt.is_none() {
        tree = tree.child(forge::replace_view(s, &palette, w, h));
    }
    #[cfg(feature = "workspace-experimental")]
    if let Some(review) = collect::overlay(s, cx, &palette, w, h) {
        tree = tree.child(review);
    }
    session::project_overlay(s, &palette, w, h, tree)
}

fn extended_modifier(tx: &Tx) -> bool {
    let state = tx.key_modifier_state();
    state.alt_graph() || state.hyper() || state.xkb_meta()
}

// Rune calls capture before the focused control and on_key either with no
// focus or after the control declined a key. Both routes must respect the
// same owner, including the gap between opening a field and mounting it.
fn local_keyboard(s: &Studio, tx: &Tx) -> bool {
    tx.text_focused()
        || s.welcome.is_some()
        || (s.edit.tempo_entry.is_some()
            && float::Panel::from_window_key(tx.window_key()).is_none())
        || s.project_path.owns_keyboard(tx)
        || s.collect.reviewing()
        || s.prompt.is_some()
        || s.forge.replace.is_some()
        || s.commands.is_open()
        || s.dock.modal()
        || extended_modifier(tx)
}

pub(crate) fn studio_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if local_keyboard(s, tx) || s.link.open {
        return false;
    }
    #[cfg(feature = "workspace-experimental")]
    if workspace::menu_open(s) {
        return false;
    }
    if menus::keyboard(s, event, tx) {
        return true;
    }
    if s.menus.is_open() {
        return false;
    }
    // Shifted digit chords (Ctrl+Shift+2…) cannot match Key::Command('2'):
    // Shift remaps the digit's character, so they arrive as Command('@') on a
    // US layout — and as something else again on others. Match the physical
    // key instead, as the framework documents for shifted shortcuts.
    if event.mods.cmd && event.mods.shift {
        use rune::PhysicalKeyCode as PK;
        let panel = match tx.physical_key() {
            Some(PK::Digit2) => Some(float::Panel::Mixer),
            Some(PK::Digit3) => Some(float::Panel::Devices),
            Some(PK::Digit4) => Some(float::Panel::Editor),
            Some(PK::Digit7) => Some(float::Panel::Browser),
            _ => None,
        };
        if let Some(panel) = panel {
            float::toggle_float(s, panel, tx);
            return true;
        }
    }
    // A chord the OS/text editor deliberately distinguishes from a standard
    // edit (e.g. AltGr+A or Super+Ctrl+A) isn't a clip edit either.
    if matches!(
        event.key,
        rune::Key::Command('a' | 'c' | 'x' | 'v' | 'd' | 'j' | 'z' | 'y')
    ) && event.edit_command_on(tx.key_platform()).is_none()
    {
        return false;
    }
    #[cfg(feature = "workspace-experimental")]
    if automation::compose::blocks_shortcut(s, event, tx) {
        return true;
    }
    #[cfg(feature = "workspace-experimental")]
    if workspace::catalogue_shortcut(s, event, tx) {
        return true;
    }
    match &event.key {
        rune::Key::Function(12) => dock::diagnostics(s),
        rune::Key::Command('o') => session::open(s, tx),
        rune::Key::Command('i') => session::import_dialog(s, tx),
        rune::Key::Command('n') => session::save_dialog(s, tx, true),
        rune::Key::Command('s') if event.mods.shift => session::save_dialog(s, tx, false),
        rune::Key::Command('s') => s.save_current(tx),
        rune::Key::Command('k') => {
            // Rune remembers the exact opener across a modal. Only supply
            // one when the shortcut came from an unfocused window surface.
            if tx.focused().is_none() {
                tx.focus("commands", true);
            }
            commands::open(s);
        }
        #[cfg(target_os = "macos")]
        rune::Key::Command(',') if !event.mods.alt && !event.mods.shift && s.welcome.is_none() => {
            s.switch(Page::Settings)
        }
        rune::Key::Command('j') if matches!(s.page, Page::Arrange | Page::Edit | Page::Bounce) => {
            bounce::consolidate(s)
        }
        rune::Key::Command('2') => {
            bottom::select(s, layout::BottomTab::Mixer);
            #[cfg(feature = "workspace-experimental")]
            if s.bottom_tab_visible(layout::BottomTab::Mixer)
                && !float::Panel::Mixer.floated(s)
                && mix::can_focus_bank(s, tx)
            {
                tx.focus_when_shown("mix-bank", true);
            }
        }
        rune::Key::Command('3') => bottom::select(s, layout::BottomTab::Devices),
        rune::Key::Command('7') => s.toggle_browser(tx),
        rune::Key::Command('9') => s.switch(Page::Routing),
        rune::Key::Text(k) if event.mods.alt && k == "5" => s.switch(Page::Routing),
        rune::Key::Command('1'..='9') | rune::Key::Text(_)
            if event.mods.alt || matches!(event.key, rune::Key::Command(_)) =>
        {
            let Some(page) = s.commands.navigation(event, tx) else {
                return false;
            };
            commands::show(s, tx, page);
        }
        rune::Key::Command('e') => s.edit_selected(),
        rune::Key::Command('z') if !event.mods.shift => s.undo(),
        rune::Key::Command('z' | 'y') => s.redo(),
        rune::Key::Text(_) | rune::Key::Delete if !event.mods.is_empty() => return false,
        _ => return edit::shortcut(s, event),
    }
    true
}

pub(crate) fn studio_key_capture(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    // A held Escape must not cancel a second layer after the first closes.
    if event.key == rune::Key::Escape && tx.key_repeat() {
        return true;
    }
    if s.capture_path_key(event, tx) {
        return true;
    }
    #[cfg(feature = "workspace-experimental")]
    if workspace::menu_open(s) {
        return false;
    }
    if local_keyboard(s, tx)
        || s.link.open
        || s.menus.is_open()
        || s.menus.access_keys_active()
        // The Welcome screen is not a transport surface at all: while it is
        // up, Space belongs to its focused controls (the recovery modal's
        // Recover/dismiss in particular), never to transport.
        || s.welcome.is_some()
    {
        return false;
    }
    if !s.project_path.active()
        && (output::capture_path_key(s, event, tx)
            || browser::import::capture_path_key(s, event, tx)
            || mix::capture_entry_key(s, event, tx)
            || fx::exact::capture(s, event, tx))
    {
        return true;
    }
    if tx.focus_within("forge-editor") && forge::keybed::physical_down(s, event, tx) {
        return true;
    }
    if typing::down(s, event, tx) {
        return true;
    }
    // Route the first press to Rune's focused on_press, swallowing only
    // auto-repeat so holding either activation key creates one undo step.
    if event.mods.is_empty()
        && (event.key == rune::Key::Enter || matches!(&event.key, rune::Key::Text(k) if k == " "))
        && tx.focused() == Some("forge-enabled")
    {
        return tx.key_repeat();
    }
    match &event.key {
        rune::Key::Command('q') if !event.mods.alt && !event.mods.shift => {
            s.request(Transition::Quit, tx);
        }
        rune::Key::Text(k)
            if k == " " && (event.mods.is_empty() || event.mods == rune::Mods::SHIFT) =>
        {
            // Consume the whole hold, even if Stop was clicked since key-down.
            if tx.key_repeat() {
                return true;
            }
            if s.performance_take.recording() {
                performance_take::stop_for_review(s, tx);
            } else if event.mods.shift {
                s.toggle();
            } else {
                s.play_stop();
            }
        }
        _ => return false,
    }
    true
}

fn main() -> anyhow::Result<()> {
    let first_arg = std::env::args_os().nth(1);
    if first_arg
        .as_deref()
        .is_some_and(|arg| arg == "--version" || arg == "-V")
    {
        println!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if first_arg.as_deref() == Some(std::ffi::OsStr::new(rizz_plugin::scan::SCAN_SUBCOMMAND)) {
        let (plugin, out) = rizz_plugin::scan::parse_child_args(std::env::args_os().skip(2))
            .ok_or_else(|| anyhow::anyhow!("Expected --one <module> --out <report>"))?;
        std::process::exit(rizz_plugin::scan::run_child(
            &plugin,
            &out,
            rizz_plugin_clap::scan_one,
        ));
    }
    // Project selection: positional argument (double-click association and
    // shell use), then the RIZZ_PROJECT override, then startup preferences.
    // Only prepare bundled media when actually opening the demo.
    let positional = positional_project_arg();
    let explicit = positional.or_else(|| std::env::var_os("RIZZ_PROJECT").map(PathBuf::from));
    // Startup behavior applies only when no explicit project is given —
    // double-clicking a project file or passing one on the command line must
    // never detour through a welcome screen (Logic's chooser works the same).
    let prefs = layout::Layout::load(&link::AppPaths::local().local);
    let behavior = if explicit.is_some() {
        layout::StartupBehavior::LastProject // unused; no welcome either way
    } else {
        prefs.startup
    };
    let mut pending_template: Option<&'static templates::TemplateSpec> = None;
    let mut show_welcome = false;
    let has_explicit = explicit.is_some();
    let path = match explicit {
        Some(path) => path,
        None => match behavior {
            layout::StartupBehavior::Welcome | layout::StartupBehavior::LastProject => {
                if matches!(behavior, layout::StartupBehavior::LastProject)
                    && let Some(recent) = prefs.recents.last_existing()
                {
                    recent.path.clone()
                } else {
                    show_welcome = true;
                    welcome::startup_demo()?
                }
            }
            layout::StartupBehavior::Blank => blank_project_path(),
            layout::StartupBehavior::Template => {
                let spec = templates::by_id(&prefs.default_template).unwrap_or(&templates::EMPTY);
                pending_template = Some(spec);
                blank_project_path()
            }
        },
    };
    // Blank/Template startups name a project that does not exist yet: create
    // it through the ordinary controller path first, then open it like any
    // other project. The parent folder is created as needed — first launch on
    // a new machine has no RizzDAW Projects directory.
    let blank_boot = !has_explicit
        && matches!(
            behavior,
            layout::StartupBehavior::Blank | layout::StartupBehavior::Template
        );
    let opened = if blank_boot {
        // A collision is not consent to open or modify an existing project.
        // Propagate failure before either the relink or template flows.
        Ok(create_startup_project(&path)?)
    } else if show_welcome {
        welcome_backdrop(path.clone())
    } else {
        Score::open(&path)
    };
    let mut state = match opened {
        Ok(song) => Studio::new(song),
        Err(e) if !show_welcome => {
            let Ok(demo) = welcome::startup_demo() else {
                return Err(e);
            };
            if path == demo || !demo.is_file() {
                return Err(e);
            }
            let Ok(backdrop) = Score::open(&demo) else {
                return Err(e);
            };
            let mut s = Studio::new(backdrop);
            if !relink::offer(&mut s, &path) {
                return Err(e);
            }
            s
        }
        Err(e) => return Err(e),
    };
    // Process boot is one of the two places the remembered output is
    // reapplied (the session rebuild is the other); the constructor itself
    // never does it — see reapply_remembered_output.
    reapply_remembered_output(&mut state);
    // A fresh blank/template project is configured through the public edit
    // API and saved before the first frame, so the musician never sees a
    // dirty half-built session.
    if let Some(spec) = pending_template.take() {
        state.pending_template = Some(spec);
        apply_pending_template(&mut state);
    }
    if show_welcome {
        state.welcome = Some(welcome::State::default());
    }
    // Explicit project opens are user intent and belong in recent-project
    // memory; so do freshly created blank/template projects. Only the
    // implicit demo boot (the welcome hub's backdrop) is excluded.
    if !show_welcome && path.is_file() {
        state.layout.recents.record(&path);
        state.layout.mark();
        state.layout.flush(&state.paths.local);
    }

    // Opt-in verification hook: start playback as soon as the event loop runs.
    if std::env::var_os("RIZZ_AUTOPLAY").is_some() {
        state.run(Controller::play);
    }
    // Restore the main window's desktop placement from the last session. Tests
    // never load real layout state, so this is a no-op there.
    let main_placement = state.layout.placement_main.map(float::decode_placement_pub);
    let spec = AppSpec {
        min_size: Some((640., 400.)),
        poll: Some(poll),
        scenes: &[
            ("arrange-sounds", |s| {
                timeline_tools::show(s, timeline_tools::Tool::Sounds)
            }),
            ("arrange-input", |s| s.timeline.recording = true),
            ("arrange-slice", |s| {
                timeline_tools::show(s, timeline_tools::Tool::Sampler)
            }),
            ("precision", |s: &mut Studio| s.set_style(Style::Precision)),
            ("instrument", |s| s.set_style(Style::Instrument)),
            ("minimal", |s| s.set_style(Style::Minimal)),
            ("mixer", |s| s.switch(Page::Mixer)),
            ("mix-dock", |s| {
                // The docked bottom-panel mixer: the context compact strip
                // tiers actually serve. Direct layout writes keep the capture
                // deterministic (see forge-editor-docked above).
                if s.page != Page::Arrange {
                    s.switch(Page::Arrange);
                }
                s.layout.bottom_tab = layout::BottomTab::Mixer;
                s.layout.bottom_open = true;
            }),
            ("devices", |s| s.switch(Page::Devices)),
            ("devices-reverb", |s| {
                // The small-window layout regression scene: a Reverb pedal
                // open on the first track's chain so the pedal chrome,
                // control labels and footer are all exercised at once.
                let target = s
                    .song
                    .doc()
                    .tracks()
                    .first()
                    .map(|track| rizz_core::edit::DeviceTarget::Track(track.id()));
                if let Some(target) = target {
                    let mut added = None;
                    s.run(|c| {
                        added =
                            Some(c.insert_builtin(target, 0, rizz_core::BuiltinKind::Reverb)?);
                        Ok(())
                    });
                    s.fx.select(added);
                }
                s.forge.open = false;
                s.switch(Page::Devices);
            }),
            ("devices-bypass", |s| {
                // Bypass rendering witness: two pedals with the first one off,
                // so the compact chain's bypass treatment sits beside an
                // enabled pedal for direct comparison.
                let target = s
                    .song
                    .doc()
                    .tracks()
                    .first()
                    .map(|track| rizz_core::edit::DeviceTarget::Track(track.id()));
                if let Some(target) = target {
                    let mut first = None;
                    s.run(|c| {
                        first =
                            Some(c.insert_builtin(target, 0, rizz_core::BuiltinKind::Reverb)?);
                        c.insert_builtin(target, 1, rizz_core::BuiltinKind::Delay)?;
                        Ok(())
                    });
                    if let Some(device) = first {
                        s.run(|c| c.set_builtin_enabled(target, device, false));
                    }
                }
                s.forge.open = false;
                s.switch(Page::Devices);
            }),
            ("forge-editor", forge::open_first_editor),
            #[cfg(feature = "workspace-experimental")]
            ("compose-forge", workspace::capture),
            #[cfg(feature = "workspace-experimental")]
            ("compose-eq", workspace::capture_eq),
            #[cfg(feature = "workspace-experimental")]
            ("compose-grains", workspace::capture_grains),
            #[cfg(feature = "workspace-experimental")]
            ("compose-precision", workspace::capture_precision),
            #[cfg(feature = "workspace-experimental")]
            ("compose-oscillator", workspace::capture_oscillator),
            #[cfg(feature = "workspace-experimental")]
            ("compose-audio", workspace::capture_audio),
            #[cfg(feature = "workspace-experimental")]
            ("compose-sounds", workspace::capture_sounds),
            #[cfg(feature = "workspace-experimental")]
            ("compose-split", workspace::capture_split),
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            ("compose-pattern", workspace::capture_pattern),
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            ("compose-strings", workspace::capture_strings),
            #[cfg(feature = "workspace-experimental")]
            ("sound-design", workspace::capture_automation),
            #[cfg(feature = "workspace-experimental")]
            ("rack-inserts", workspace::capture_rack),
            ("forge-playable", forge::open_first_playable),
            ("forge-filter1", |s| {
                forge::open_first_editor_filter1(s);
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-osc1", |s| {
                forge::open_first_editor_osc1(s);
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-lfo1", |s| {
                forge::open_first_editor_lfo1(s);
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-matrix", |s| {
                forge::open_first_editor_matrix(s);
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-adsr1", |s| {
                forge::open_first_editor_env1(s);
                // The cohesive ENV1 section on the Devices page, where the
                // deep editor has the height the canonical frame requires.
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-adsr2", |s| {
                forge::open_first_editor_env2(s);
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-voice", |s| {
                forge::open_first_editor_voice(s);
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-macros", |s| {
                forge::open_first_editor_macros(s);
                if s.page != Page::Devices {
                    s.switch(Page::Devices);
                }
            }),
            ("forge-picker", |s| {
                forge::open_first_picker(s);
                if s.page != Page::Arrange {
                    s.switch(Page::Arrange);
                }
                s.layout.bottom_tab = layout::BottomTab::Devices;
                s.layout.bottom_open = true;
            }),
            ("forge-playable-docked", |s| {
                forge::open_first_playable(s);
                // Same direct layout writes as forge-editor-docked: the
                // bottom Devices panel is the playable surface's primary
                // musician context.
                if s.page != Page::Arrange {
                    s.switch(Page::Arrange);
                }
                s.layout.bottom_tab = layout::BottomTab::Devices;
                s.layout.bottom_open = true;
            }),
            ("forge-matrix-docked", |s| {
                forge::open_first_editor_matrix(s);
                // Same direct layout writes as forge-editor-docked; the
                // overflow geometry is the point of the scene: two matrix
                // rows at docked heights must keep tabs and Apply pinned.
                if s.page != Page::Arrange {
                    s.switch(Page::Arrange);
                }
                s.layout.bottom_tab = layout::BottomTab::Devices;
                s.layout.bottom_open = true;
            }),
            ("forge-editor-docked", |s| {
                forge::open_first_editor(s);
                // Direct layout writes: bottom::select zooms when the tab is
                // already active, and persisted layout makes captures
                // non-deterministic across runs.
                if s.page != Page::Arrange {
                    s.switch(Page::Arrange);
                }
                s.layout.bottom_tab = layout::BottomTab::Devices;
                s.layout.bottom_open = true;
            }),
            ("edit", |s| s.switch(Page::Edit)),
            ("notes", |s| s.switch(Page::Notes)),
            ("drums", |s| s.switch(Page::Drums)),
            ("commands", commands::open),
            ("link", link::show),
            ("dock", |s| {
                // Direct layout write: toggle() depends on the incoming open
                // state, which made captures profile-dependent — a fresh
                // profile defaults to open, so toggling closed the panel and
                // the scene never contained bottom-slot.
                if s.page != Page::Arrange {
                    s.switch(Page::Arrange);
                }
                s.layout.bottom_open = true;
            }),
            ("help", dock::help),
            ("styles", dock::styles),
            ("diagnostics", dock::diagnostics),
            ("browser", |s| s.switch(Page::Browser)),
            ("forge-browser", browser::open_forge),
            ("routing", |s| s.switch(Page::Routing)),
            ("sampler", |s| s.switch(Page::Sampler)),
            ("export", |s| s.switch(Page::Output)),
            ("automation", |s| s.switch(Page::Automation)),
            ("macro-automation", |s| {
                s.switch(Page::Automation);
                s.automation.rack = true;
            }),
            ("bounce", |s| s.switch(Page::Bounce)),
            ("comp", |s| s.switch(Page::Comp)),
            ("stretch", |s| s.switch(Page::Stretch)),
            ("relink", |s| s.switch(Page::Relink)),
            ("record", |s| s.switch(Page::Record)),
            ("plugins", |s| s.switch(Page::Plugins)),
            ("tracks", |s| s.switch(Page::Tracks)),
            ("ideas", |s| s.switch(Page::Ideas)),
            ("settings", |s| s.switch(Page::Settings)),
            ("welcome", |s| {
                // The hub exactly as a returning user sees it: pinned and
                // ordinary recents (the demo project, which really exists on
                // disk, plus two plausible sessions).
                let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                let afterglow = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
                s.layout.recents.record(&afterglow);
                s.layout
                    .recents
                    .record(&std::path::PathBuf::from(r"C:\Music\Neon Sunrise.rizz"));
                let pinned = std::path::PathBuf::from(r"C:\Music\Night Drive Final.rizz");
                s.layout.recents.record(&pinned);
                s.layout.recents.set_pinned(&pinned, true);
                s.welcome = Some(welcome::State::default());
            }),
            ("welcome-fresh", |s| {
                // First launch: no recents at all.
                s.welcome = Some(welcome::State::default());
            }),
            ("tour", |s| {
                s.tour = Some(tour::State::new());
            }),
            ("unsaved-close", |s| {
                if let Some(track) = s.song.doc().tracks().first().map(|t| t.id()) {
                    s.run(|c| c.rename_track(track, "Vocal takes").map(drop));
                }
                s.prompt = Some(session::Transition::Quit);
            }),
        ],
        ..AppSpec::without_init("RizzDAW  /  Rune", (1440., 900.), view)
    };
    let mut app = studio_input(spec, state)
        .settle_ready(std::time::Duration::from_secs(10), |s: &Studio| {
            !s.browser.work_active()
                && !s.song.ctl.browser_import_active()
                && !s.song.ctl.forge_edit_active()
                && s.welcome.as_ref().is_none_or(|w| w.idle())
        })
        .on_placement(float::record_placement)
        .on_close_request(session::close_request)
        .on_quit_request(session::quit_request);
    if let Some(placement) = main_placement {
        app = app.window_placement(placement);
    }
    app.run();
    Ok(())
}

fn studio_input(mut spec: AppSpec<Studio>, state: Studio) -> rune::App<Studio> {
    spec.on_key = Some(studio_key);
    spec.with_state(state)
        .window_key("studio-main")
        // Focused controls otherwise consume Space before AppSpec::on_key.
        .on_key_capture(studio_key_capture)
        .on_key_up_capture(|s, event, tx| {
            forge::keybed::physical_up(s, event, tx) || typing::up(s, event, tx)
        })
        .on_focus(|s, focused, tx| {
            if !focused {
                fx::exact::blur(s, tx);
            }
            typing::focus(s, focused);
        })
        .modifier_keys()
}

#[cfg(test)]
mod boot_memory_tests {
    use super::*;

    fn studio_with_memory() -> Studio {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut s = Studio::new(Score::load(&source, true).expect("example project loads"));
        s.layout.audio_device_id = Some("{00000000-0000-0000-0000-000000000000}.bogus".into());
        s.layout.audio_device_name = Some("Ghost USB DAC ZZ9".into());
        s.layout.audio_sample_rate = Some(96000);
        s.layout.audio_buffer_size = Some(256);
        s
    }

    #[test]
    fn reapply_never_touches_hardware_when_explicitly_silent() {
        // Deliberate silence is a choice: no transient hardware open, no
        // probing, no failure notice — the reapply simply does not run.
        let mut s = studio_with_memory();
        s.null_explicit = true;
        s.notice.clear();
        reapply_remembered_output(&mut s);
        assert!(
            s.notice.is_empty(),
            "explicit silence suppresses the reapply entirely: {}",
            s.notice
        );
    }

    #[test]
    fn reapply_still_retries_when_null_is_automatic() {
        // Automatic null fallback is an accident, not a choice: the
        // remembered device is retried (and here fails, because the planted
        // device does not exist — proving the attempt really ran).
        let mut s = studio_with_memory();
        s.null_explicit = false;
        s.notice.clear();
        reapply_remembered_output(&mut s);
        assert!(
            s.notice.contains("Remembered audio output unavailable"),
            "automatic null must not suppress the retry: {}",
            s.notice
        );
    }

    #[test]
    fn reapply_is_inert_without_memory() {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut s = Studio::new(Score::load(&source, true).expect("example project loads"));
        s.notice.clear();
        reapply_remembered_output(&mut s);
        assert!(s.notice.is_empty(), "no memory, no reapply: {}", s.notice);
    }
}
