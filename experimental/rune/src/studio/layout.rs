//! Unified-window zone layout: left browser dock, tabbed bottom slot, floating panels.
//!
//! Follows the Studio One / Bitwig zone model: the arrangement is always central,
//! the bottom slot swaps between Mixer / Editor / Devices, and the browser docks
//! left. Zones are resizable, toggleable, and persisted to `layout.json` in the
//! app's local data directory. Panels can additionally detach into floating
//! shared windows for dual-monitor work.
use rizzdaw_rune::design::{Accent, Direction};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum BottomTab {
    Editor,
    Mixer,
    Devices,
}

impl BottomTab {
    pub fn name(self) -> &'static str {
        match self {
            BottomTab::Editor => "Editor",
            BottomTab::Mixer => "Mixer",
            BottomTab::Devices => "Devices",
        }
    }
    pub const ALL: [BottomTab; 3] = [BottomTab::Editor, BottomTab::Mixer, BottomTab::Devices];
}

/// Serializable subset of `rune::WindowPlacement` — physical pixels plus the
/// monitor-independent restore frame, enough to reopen a window where it was.
/// What launching without an explicit project does. Logic Pro's "Ask" is
/// the model for `Welcome` (the default): beginners keep the hub, power users
/// switch to reopening their last project or a blank canvas.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupBehavior {
    /// Show the welcome screen over the featured demo project.
    #[default]
    Welcome,
    /// Create a fresh timestamped blank project in the projects folder.
    Blank,
    /// Reopen the most recent project that still exists; welcome when none.
    LastProject,
    /// Instantiate the chosen default template.
    Template,
}

impl StartupBehavior {
    pub fn name(self) -> &'static str {
        match self {
            StartupBehavior::Welcome => "Welcome screen",
            StartupBehavior::Blank => "Blank project",
            StartupBehavior::LastProject => "Reopen last project",
            StartupBehavior::Template => "Default template",
        }
    }
    pub fn next(self) -> Self {
        match self {
            StartupBehavior::Welcome => StartupBehavior::Blank,
            StartupBehavior::Blank => StartupBehavior::LastProject,
            StartupBehavior::LastProject => StartupBehavior::Template,
            StartupBehavior::Template => StartupBehavior::Welcome,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct SavedPlacement {
    pub position: (i32, i32),
    pub content_size: (u32, u32),
    pub scale: f64,
    pub maximized: bool,
    pub full_screen: bool,
    pub restore: Option<((i32, i32), (u32, u32))>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub browser_open: bool,
    /// Browser dock width in points at scale 1.0.
    pub browser_width: f32,
    pub bottom_open: bool,
    /// Legacy shared bottom height in points at scale 1.0. Files written before
    /// per-tab heights use it as the seed for all three tabs; new sessions keep
    /// it as a compatibility mirror of the most recently resized tab.
    pub bottom_height: f32,
    /// Editor-tab bottom slot height in points at scale 1.0.
    pub bottom_height_editor: f32,
    /// Mixer-tab bottom slot height in points at scale 1.0.
    pub bottom_height_mixer: f32,
    /// Devices-tab bottom slot height in points at scale 1.0.
    pub bottom_height_devices: f32,
    pub bottom_tab: BottomTab,
    /// Visual direction (theme). Missing in pre-appearance-preference files,
    /// where the historical startup default was Precision.
    pub theme: Direction,
    /// User-selected accent override; `None` keeps the theme's authored accent.
    pub accent: Option<Accent>,
    /// Interface density (UI zoom), 1.0 when unset. Persisted so a musician
    /// sets it once per machine; missing in pre-density-preference files.
    pub ui_zoom: Option<f32>,
    /// Detached panels reopen on launch (positions restored too, when known).
    pub float_mixer: bool,
    pub float_devices: bool,
    #[cfg(feature = "workspace-experimental")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub float_mixer_devices: Option<crate::float::SavedGroup>,
    pub float_editor: bool,
    pub float_browser: bool,
    /// Last desktop placement of the main window and of each floating window.
    pub placement_main: Option<SavedPlacement>,
    pub placement_mixer: Option<SavedPlacement>,
    pub placement_devices: Option<SavedPlacement>,
    pub placement_editor: Option<SavedPlacement>,
    pub placement_browser: Option<SavedPlacement>,
    /// Startup behavior when no explicit project is given.
    pub startup: StartupBehavior,
    /// Recent-project memory (pinned entries lead; recovery artifacts never enter).
    pub recents: crate::recents::Recents,
    /// The quick tour has been completed or skipped; Help can always restart it.
    pub tour_done: bool,
    /// Template instantiated by the Template startup behavior.
    pub default_template: String,
    /// Remembered hardware output device id from Settings — stable across
    /// restarts and matched first. `None` follows the system default output,
    /// the behavior before this preference existed.
    pub audio_device_id: Option<String>,
    /// Remembered device display name — the fallback match when the id
    /// changed (devices can be re-enumerated on another port).
    pub audio_device_name: Option<String>,
    /// Requested sample rate from the same Apply gesture; `None` uses the
    /// device's own rate.
    pub audio_sample_rate: Option<u32>,
    /// Requested buffer size in frames from the same Apply gesture.
    pub audio_buffer_size: Option<u32>,
    /// Runtime-only: floating windows reopen once, on the first poll after launch.
    #[serde(skip)]
    pub floats_restored: bool,
    /// Runtime-only: layout changed since last save; poll() flushes at most every 1.5s.
    #[serde(skip)]
    pub dirty: bool,
    #[serde(skip)]
    last_save: Option<std::time::Instant>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            browser_open: false,
            browser_width: 320.0,
            bottom_open: true,
            bottom_height: 300.0,
            bottom_height_editor: 300.0,
            bottom_height_mixer: 300.0,
            bottom_height_devices: 300.0,
            bottom_tab: BottomTab::Editor,
            theme: Direction::Precision,
            accent: None,
            ui_zoom: None,
            float_mixer: false,
            float_devices: false,
            #[cfg(feature = "workspace-experimental")]
            float_mixer_devices: None,
            float_editor: false,
            float_browser: false,
            placement_main: None,
            placement_mixer: None,
            placement_devices: None,
            placement_editor: None,
            placement_browser: None,
            startup: StartupBehavior::Welcome,
            recents: crate::recents::Recents::default(),
            tour_done: false,
            default_template: "empty".to_string(),
            audio_device_id: None,
            audio_device_name: None,
            audio_sample_rate: None,
            audio_buffer_size: None,
            floats_restored: false,
            dirty: false,
            last_save: None,
        }
    }
}

impl Layout {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("layout.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            return Self::default();
        };
        let has_editor = value.get("bottom_height_editor").is_some();
        let has_mixer = value.get("bottom_height_mixer").is_some();
        let has_devices = value.get("bottom_height_devices").is_some();
        let mut layout = serde_json::from_value::<Self>(value).unwrap_or_default();
        // Versions before per-tab heights stored one shared bottom_height. Seed
        // each missing tab from it exactly once; after the first resize all three
        // keys are present and this migration no longer applies.
        if !has_editor {
            layout.bottom_height_editor = layout.bottom_height;
        }
        if !has_mixer {
            layout.bottom_height_mixer = layout.bottom_height;
        }
        if !has_devices {
            layout.bottom_height_devices = layout.bottom_height;
        }
        layout
    }

    pub fn save(&mut self, dir: &Path) {
        if !self.dirty {
            return;
        }
        if self
            .last_save
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(1500))
        {
            return;
        }
        self.flush(dir);
    }

    /// Unthrottled flush for teardown paths: a musician who closes or quits
    /// immediately after Save As must not lose the recents update because a
    /// routine flush happened moments earlier. The throttle exists for poll
    /// traffic, never for the last chance to persist.
    pub fn flush(&mut self, dir: &Path) {
        if !self.dirty {
            return;
        }
        // Throttle failed attempts too, but keep the changes pending for retry.
        self.last_save = Some(std::time::Instant::now());
        if self.write(dir).is_ok() {
            self.dirty = false;
        }
    }

    fn write(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let bytes = serde_json::to_vec_pretty(self)?;
        // Only rename or clean up a staging file owned by this attempt.
        let tmp = dir.join(format!("layout.json.{}.tmp", uuid::Uuid::new_v4()));
        let mut file = fs::File::create_new(&tmp)?;
        let written = file.write_all(&bytes);
        drop(file);
        written
            .and_then(|()| fs::rename(&tmp, dir.join("layout.json")))
            .inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            })
    }

    pub fn mark(&mut self) {
        self.dirty = true;
    }

    /// Clamp browser width in points to a sane range for the window.
    pub fn browser_width(&self, u: f32, w: f32) -> f32 {
        (self.browser_width * u).clamp(240.0 * u, (w * 0.45).max(240.0 * u))
    }

    /// The remembered height for one bottom tab, in points at scale 1.0.
    pub fn bottom_tab_height(&self, tab: BottomTab) -> f32 {
        match tab {
            BottomTab::Editor => self.bottom_height_editor,
            BottomTab::Mixer => self.bottom_height_mixer,
            BottomTab::Devices => self.bottom_height_devices,
        }
    }

    /// Remember one tab's height in points at scale 1.0. The legacy shared
    /// field mirrors the write so older layout readers still see a plausible
    /// height, while the per-tab fields are authoritative going forward.
    pub fn set_bottom_tab_height(&mut self, tab: BottomTab, height: f32) {
        match tab {
            BottomTab::Editor => self.bottom_height_editor = height,
            BottomTab::Mixer => self.bottom_height_mixer = height,
            BottomTab::Devices => self.bottom_height_devices = height,
        }
        self.bottom_height = height;
    }

    /// Clamp the active tab's bottom height in points to a sane range for the window.
    pub fn bottom_height(&self, u: f32, avail: f32) -> f32 {
        (self.bottom_tab_height(self.bottom_tab) * u)
            .clamp(150.0 * u, (avail * 0.68).max(150.0 * u))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_save_stays_dirty_and_retries_after_throttle() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("rune-layout-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir)?;
        let config = dir.join("config");
        fs::write(&config, b"not a directory")?;
        let mut layout = Layout::default();
        layout.mark();
        layout.save(&config);
        assert!(layout.dirty);
        assert!(layout.last_save.is_some());

        fs::remove_file(&config)?;
        layout.browser_open = true;
        layout.save(&config);
        assert!(layout.dirty);
        assert!(!config.exists());

        // Simulate the next eligible poll without sleeping.
        layout.last_save =
            std::time::Instant::now().checked_sub(std::time::Duration::from_millis(1500));
        layout.save(&config);
        assert!(!layout.dirty);
        assert!(Layout::load(&config).browser_open);
        fs::remove_dir_all(dir)
    }

    #[test]
    fn failed_rename_allows_immediate_flush_without_touching_other_temp() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("rune-layout-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir)?;
        let target = dir.join("layout.json");
        fs::create_dir(&target)?;
        let other = dir.join("layout.json.tmp");
        fs::write(&other, b"other writer")?;
        let mut layout = Layout::default();
        layout.set_bottom_tab_height(BottomTab::Mixer, 417.0);
        layout.mark();
        layout.flush(&dir);
        assert!(layout.dirty);
        assert_eq!(fs::read(&other)?, b"other writer");
        assert_eq!(fs::read_dir(&dir)?.count(), 2, "leaked staging file");

        fs::remove_dir(target)?;
        layout.flush(&dir);
        assert!(!layout.dirty);
        assert_eq!(Layout::load(&dir).bottom_height_mixer, 417.0);
        assert_eq!(fs::read(&other)?, b"other writer");
        fs::remove_dir_all(dir)
    }

    #[test]
    fn remembered_audio_output_round_trips() {
        let mut layout = Layout::default();
        assert!(layout.audio_device_id.is_none(), "no memory by default");
        layout.audio_device_id = Some("{0.0.0}.guid".into());
        layout.audio_device_name = Some("Speakers (USB DAC)".into());
        layout.audio_sample_rate = Some(96_000);
        layout.audio_buffer_size = Some(256);
        let text = serde_json::to_string(&layout).unwrap();
        let back: Layout = serde_json::from_str(&text).unwrap();
        assert_eq!(back.audio_device_id.as_deref(), Some("{0.0.0}.guid"));
        assert_eq!(
            back.audio_device_name.as_deref(),
            Some("Speakers (USB DAC)")
        );
        assert_eq!(back.audio_sample_rate, Some(96_000));
        assert_eq!(back.audio_buffer_size, Some(256));
    }

    #[test]
    fn layout_files_without_audio_memory_still_load() {
        // Files written before the preference existed carry no audio keys;
        // they must load with the follow-the-default memory rather than fail.
        let text = r#"{"browser_open":true,"startup":"welcome"}"#;
        let layout: Layout = serde_json::from_str(text).unwrap();
        assert!(layout.audio_device_id.is_none());
        assert!(layout.audio_device_name.is_none());
        assert!(layout.audio_sample_rate.is_none());
        assert!(layout.audio_buffer_size.is_none());
        assert!(layout.browser_open);
    }
    /// FRONTEND W094.1 item 6 — workspace layout restore: every arrangement
    /// field a musician can change round-trips exactly through save→load, and
    /// per-tab heights never migrate into the wrong tab.
    #[test]
    fn frontend_workspace_arrangement_round_trips_exactly() {
        let dir = std::env::temp_dir().join(format!("layout-rt-{}", uuid::Uuid::new_v4()));
        let mut layout = Layout::default();
        layout.browser_open = true;
        layout.browser_width = 333.;
        layout.bottom_open = true;
        layout.bottom_height = 260.;
        layout.bottom_height_editor = 211.;
        layout.bottom_height_mixer = 322.;
        layout.bottom_height_devices = 183.;
        layout.bottom_tab = BottomTab::Devices;
        layout.float_mixer = true;
        layout.float_editor = true;
        layout.ui_zoom = Some(1.25);
        layout.dirty = true;
        layout.flush(&dir);
        assert!(!layout.dirty, "flush must succeed in a writable temp dir");
        let restored = Layout::load(&dir);
        assert_eq!(restored.browser_open, layout.browser_open);
        assert_eq!(restored.browser_width, layout.browser_width);
        assert_eq!(restored.bottom_open, layout.bottom_open);
        assert_eq!(restored.bottom_tab, layout.bottom_tab);
        assert_eq!(
            restored.bottom_tab_height(BottomTab::Editor),
            211.,
            "editor height must restore to the editor tab"
        );
        assert_eq!(
            restored.bottom_tab_height(BottomTab::Mixer),
            322.,
            "mixer height must restore to the mixer tab"
        );
        assert_eq!(
            restored.bottom_tab_height(BottomTab::Devices),
            183.,
            "devices height must restore to the devices tab"
        );
        assert!(restored.float_mixer);
        assert!(restored.float_editor);
        assert_eq!(restored.ui_zoom, Some(1.25));
        // Legacy seeding: a file with only the shared height seeds every tab
        // exactly once, without touching explicit per-tab values. Build the
        // legacy file from the real serializer, then strip keys — hand-written
        // JSON cannot drift from the schema.
        let legacy = dir.join("legacy");
        std::fs::create_dir_all(&legacy).unwrap();
        let mut legacy_layout = Layout::default();
        legacy_layout.bottom_height = 250.;
        legacy_layout.bottom_height_mixer = 315.;
        legacy_layout.dirty = true;
        legacy_layout.flush(&legacy);
        let text = std::fs::read_to_string(legacy.join("layout.json")).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .retain(|k, _| k != "bottom_height_editor" && k != "bottom_height_devices");
        std::fs::write(
            legacy.join("layout.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        let migrated = Layout::load(&legacy);
        assert_eq!(
            migrated.bottom_tab_height(BottomTab::Mixer),
            315.,
            "explicit per-tab wins"
        );
        assert_eq!(
            migrated.bottom_tab_height(BottomTab::Editor),
            250.,
            "missing seeds from shared"
        );
        assert_eq!(migrated.bottom_tab_height(BottomTab::Devices), 250.);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
