//! Docked panels: the browser (left), and the mixer and device chain (bottom).
//!
//! Mixer and device-chain rendering is implemented by the pure T-21 views.
//! All editing actions return to the stable-ID model, including gesture edges.

use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportClass,
    ViewportCommand,
};
use rizz_core::edit::DeviceTarget;
use rizz_core::{BuiltinKind, DeviceId};

use super::Intents;
use super::detached::{
    DetachablePanel, DetachedPreferences, Display, WindowPlan, capture_placement, resolve_placement,
};
use super::layout::{BrowserTab, DockTab, LayoutState};
use crate::keymap::CommandId;
use crate::model::{FileDragPayload, MeterReading, ModelAction, UiModel};
use crate::theme::{
    self, ACCENT_A, BG, Icon, PANEL, RADIUS_CONTROL, STROKE, TEXT, TEXT_DIM, lerp_color,
};
use crate::toasts;
use crate::views::StereoMeterData;
use crate::views::devices::{
    CompressorLiveData, DeviceCardData, DeviceChainAction, DeviceChainData, DeviceChainView,
    DevicePickerEntry,
};
use crate::views::mixer::{
    MasterStripData, MixerAction, MixerData, MixerStripData, MixerView, Route, RoutingEdit,
};
use crate::widgets::tabs::segmented;

mod library;
pub use crate::vm::browser::{LibraryAction, LibraryTarget};
pub use library::{LibraryView, Sample, SoundKind, Wave};

/// MIDI stays separate from audio file imports. Capture the document at
/// drag start, but resolve the lane and its grid only at release.
#[derive(Clone)]
pub struct MidiSource {
    pub path: String,
    pub catalog: std::sync::Weak<Vec<Sample>>,
    pub epoch: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiDestination {
    NewTrack,
    Selected(Option<rizz_core::TrackId>),
    Lane(rizz_core::TrackId, i64),
    Conflict,
}

#[derive(Clone)]
pub struct MidiPlacement {
    pub source: MidiSource,
    pub destination: MidiDestination,
}

impl MidiPlacement {
    fn id(ctx: &egui::Context) -> egui::Id {
        egui::Id::unique((ctx.viewport_id(), "browser MIDI placement"))
    }

    pub fn send(mut self, ctx: &egui::Context) {
        let id = Self::id(ctx);
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|m| {
            if m.get_temp::<(u64, Self)>(id)
                .is_some_and(|(p, _)| p == pass)
            {
                self.destination = MidiDestination::Conflict;
            }
            m.insert_temp(id, (pass, self));
        });
    }

    pub fn take(ctx: &egui::Context) -> Option<Self> {
        let id = Self::id(ctx);
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|m| {
            let pending = m.get_temp::<(u64, Self)>(id);
            m.remove::<(u64, Self)>(id);
            pending
                .filter(|(p, _)| *p == pass)
                .map(|(_, action)| action)
        })
    }
}

// Desktop-only, single-pass activation mailbox.
pub struct LibraryMailbox;
impl LibraryMailbox {
    fn id(ctx: &egui::Context) -> egui::Id {
        egui::Id::unique((ctx.viewport_id(), "library activation"))
    }
    pub(crate) fn send(ctx: &egui::Context, kind: SoundKind, target: LibraryTarget) {
        let id = Self::id(ctx);
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|m| m.insert_temp(id, (pass, LibraryAction { kind, target })));
    }
    pub fn take(ctx: &egui::Context) -> Option<LibraryAction> {
        let id = Self::id(ctx);
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|m| {
            let pending = m.get_temp::<(u64, LibraryAction)>(id);
            m.remove::<(u64, LibraryAction)>(id);
            pending
                .filter(|(p, _)| *p == pass)
                .map(|(_, action)| action)
        })
    }
}

/// Non-document information supplied by the host application each frame.
#[derive(Debug)]
pub struct DockInput {
    pub chain: DeviceChainData,
    pub files: LibraryView,
    pub plugins: Vec<(String, bool)>,
    pub master_latency: u32,
}

#[derive(Debug)]
pub enum DockAction {
    Chain(ChainAction),
    ChooseFolder,
    RefreshFolder,
    Preview(String),
    InspectSound(String),
    Favorite(String),
    SyncLoops(bool),
    LoadKit(String),
    OpenSong(String),
    StopPreview,
    AddSample(String),
    LoadSampler(String),
    /// WAV from the OS dropped onto the Sampler launcher.
    ExternalSampler(String),
    Insert(String),
    Presets(DeviceId),
    PluginControls,
}

#[derive(Debug)]
pub enum ChainAction {
    Factory(&'static str),
    Copy(Option<DeviceId>),
    Paste,
    Load,
    Save,
}

impl super::RizzUi {
    /// Only decode routing extensions when the immutable snapshot changes.
    pub fn project_mixer_routes(
        &mut self,
        doc: &std::sync::Arc<rizz_core::Document>,
        read: impl Fn(&rizz_core::Track) -> Option<Route>,
    ) {
        if self.docks.routed.as_ptr() != std::sync::Arc::as_ptr(doc) {
            self.docks.mixer_view.routes = Some(
                doc.tracks()
                    .iter()
                    .filter_map(|t| Some((t.id(), read(t)?)))
                    .collect(),
            );
            self.docks.routed = std::sync::Arc::downgrade(doc);
        }
    }

    /// Lazy projection shared by both mixer placements and the device cards.
    pub fn project_mixer_strips(
        &mut self,
        revision: Option<u64>,
        read: impl FnOnce() -> Vec<crate::vm::mixer::Strip>,
    ) {
        let view = &mut self.docks.mixer_view;
        if view.revision != revision {
            view.revision = revision;
            view.strips = read().into_iter().map(|s| (s.track, s)).collect();
        }
    }

    pub fn take_mixer_edit(&mut self) -> Option<RoutingEdit> {
        self.docks.mixer_view.routing_edit.take()
    }

    /// Same guard and continuation as a project from the palette.
    pub fn open_song(&mut self, path: String, model: &mut dyn UiModel) {
        self.guard(super::GuardedAction::OpenBrowserSong(path), model);
    }
    pub fn project_docks(&mut self, input: DockInput) {
        self.docks.live = Some(input);
    }
    /// Replace the live device telemetry alongside the current dock input.
    pub fn project_bass_readings(
        &mut self,
        readings: impl IntoIterator<Item = (DeviceId, crate::views::devices::BassReading)>,
    ) {
        self.docks.device_view.project_bass_readings(readings);
    }
    /// Hosts using the shell's DocView projection supply per-device meters
    /// separately. Native DockInput already includes these on the cards.
    pub fn project_compressor_readings(
        &mut self,
        readings: impl IntoIterator<Item = (DeviceId, CompressorLiveData)>,
    ) {
        self.docks.compressor_readings.clear();
        self.docks.compressor_readings.extend(readings);
    }
    pub fn take_dock_actions(&mut self) -> Vec<DockAction> {
        std::mem::take(&mut self.docks.actions)
    }

    /// Toggles the mixer between the dock and its own window.
    pub(super) fn toggle_mixer_window(&mut self) {
        if self.docks.mixer_window.detached {
            self.flush_mixer_geometry();
            self.docks.mixer_window.detached = false;
            self.docks.mixer_window.initial_pending = false;
        } else {
            let state = &mut self.docks.mixer_window;
            state.detached = true;
            state.initial_pending = true;
            state.restore = Some(Restore {
                launch: true,
                ..Default::default()
            });
        }
        self.docks.full_mixer = false;
        self.layout.dock_open = true;
        self.layout.dock_tab = DockTab::Mixer;
        self.ctx.request_repaint();
    }

    /// Shows the detached mixer for this root frame. Call from the shell pass
    /// before command/action draining so intents share the same frame.
    pub(super) fn show_mixer_window(
        &mut self,
        ctx: &egui::Context,
        model: &mut dyn UiModel,
        intents: &mut Intents,
        locked: bool,
    ) {
        if !self.docks.mixer_window.detached {
            return;
        }
        if locked {
            self.finish_mixer_transition(model, true);
        }
        let panel = DetachablePanel::Mixer;
        let project = model.doc().title.clone();
        let state = &mut self.docks.mixer_window;
        let size = std::mem::take(&mut state.initial_pending).then(|| {
            state
                .plan([0.; 2])
                .inner_size
                .map(|v| v / ctx.zoom_factor())
        });
        let builder = panel.window_builder(&project, size);
        let (close, return_focus) = panel.show(ctx, builder, |ui, class, info| {
            let close = if class == ViewportClass::EmbeddedWindow {
                ui.horizontal(|ui| {
                    ui.label(panel.title(&project));
                    ui.button("Close mixer").clicked()
                })
                .inner
            } else {
                if !locked {
                    intents
                        .commands
                        .extend(crate::keymap::mixer_commands(ui.ctx()));
                }
                self.docks.mixer_window.observe(ui.ctx(), info);
                info.close_requested()
            };
            if locked {
                ui.disable();
            }
            mixer_panel(ui, &mut self.docks, model, intents);
            (
                close,
                class != ViewportClass::EmbeddedWindow && info.focused == Some(true),
            )
        });
        if close {
            intents
                .commands
                .retain(|c| *c != CommandId::ToggleMixerWindow);
            self.toggle_mixer_window();
            if return_focus {
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::Focus);
            }
        }
    }

    /// Keep the same immediate child alive while another host view owns input.
    pub fn show_locked_mixer(&mut self, ctx: &egui::Context, model: &mut dyn UiModel) {
        self.show_mixer_window(ctx, model, &mut Intents::default(), true);
        self.finish_mixer_transition(model, true);
    }

    /// Called after the shell drains this pass's edits (or drops locked intents).
    /// The previous viewport can no longer deliver the pointer release.
    pub fn finish_mixer_transition(&mut self, model: &mut dyn UiModel, locked: bool) {
        let state = &mut self.docks.mixer_window;
        if state
            .gesture_window
            .is_some_and(|window| locked || window != state.detached)
        {
            state.gesture_window = None;
            self.docks.mixer_view.cancel_gesture();
            let result = model.apply(ModelAction::EndGesture);
            self.report(result);
        }
    }

    fn flush_mixer_geometry(&mut self) {
        let state = &mut self.docks.mixer_window;
        state.prefs_dirty |= state.dirty_since.take().is_some();
    }

    /// Loads persisted placement and applies the launch preference once.
    pub fn set_detached_preferences(&mut self, mut prefs: DetachedPreferences) {
        prefs.sanitize();
        let state = &mut self.docks.mixer_window;
        state.prefs = prefs;
        state.prefs_dirty = false;
        if state.prefs.open_mixer_detached_on_launch && !state.detached {
            self.toggle_mixer_window();
        }
    }

    /// Returns updated preferences once after the host should save them.
    pub fn take_detached_preferences_update(&mut self) -> Option<DetachedPreferences> {
        let state = &mut self.docks.mixer_window;
        if state.prefs_dirty {
            state.prefs_dirty = false;
            Some(state.prefs.clone())
        } else {
            None
        }
    }

    /// Flushes debounced geometry on exit/close.
    pub fn flush_detached_preferences(&mut self) -> Option<DetachedPreferences> {
        self.flush_mixer_geometry();
        self.take_detached_preferences_update()
    }

    /// Whether the mixer is currently shown in its own viewport.
    #[must_use]
    pub fn mixer_window_detached(&self) -> bool {
        self.docks.mixer_window.detached
    }

    /// Supplies a monitor work-area snapshot from the native host.
    pub fn set_detached_displays(
        &mut self,
        displays: Vec<Display>,
        root_display: Option<usize>,
        absolute_placement: bool,
    ) {
        let state = &mut self.docks.mixer_window;
        state.root_display = root_display;
        if state.displays != displays || state.absolute_placement != absolute_placement {
            state.displays = displays;
            state.absolute_placement = absolute_placement;
            if state.detached && !state.initial_pending {
                state.restore.get_or_insert_default();
            }
        }
    }
}

/// Interaction state plus one read-only projection, never an editable mirror.
#[derive(Debug, Default)]
pub struct DockState {
    /// Browser search query.
    pub search: String,
    pub(super) results: library::Results,
    mixer_view: MixerView,
    routed: std::sync::Weak<rizz_core::Document>,
    pub(super) full_mixer: bool,
    pub(super) device_view: DeviceChainView,
    live: Option<DockInput>,
    compressor_readings: std::collections::HashMap<DeviceId, CompressorLiveData>,
    pub(super) actions: Vec<DockAction>,
    pub(super) mixer_window: MixerWindowState,
}

const GEOMETRY_DEBOUNCE: Duration = Duration::from_millis(350);

#[derive(Debug, Default)]
struct Restore {
    launch: bool,
    corrections: u8,
    dpi_waits: u8,
    flag_waits: u8,
}

/// Window placement and input state for the detached mixer viewport.
#[derive(Debug, Default)]
pub(super) struct MixerWindowState {
    pub(super) detached: bool,
    prefs: DetachedPreferences,
    displays: Vec<Display>,
    root_display: Option<usize>,
    absolute_placement: bool,
    initial_pending: bool,
    restore: Option<Restore>,
    dirty_since: Option<Instant>,
    prefs_dirty: bool,
    gesture_window: Option<bool>, // detached at BeginGesture
}

impl MixerWindowState {
    fn monitors(&self) -> &[Display] {
        if self.absolute_placement {
            &self.displays
        } else {
            &[]
        }
    }

    fn plan(&self, decorations: [f32; 2]) -> WindowPlan {
        let panel = DetachablePanel::Mixer;
        resolve_placement(
            &self.prefs.placement(panel),
            self.monitors(),
            self.root_display,
            panel.default_inner(),
            decorations,
        )
    }

    fn observe(&mut self, ctx: &egui::Context, info: &egui::ViewportInfo) {
        let panel = DetachablePanel::Mixer;
        if info.minimized == Some(true) {
            return;
        }
        let abnormal = info.maximized == Some(true) || info.fullscreen == Some(true);
        let placement = if abnormal {
            if self.restore.as_ref().is_some_and(|r| r.flag_waits > 0) {
                self.restore = None;
            }
            if let Some(restore) = &mut self.restore {
                restore.launch = false;
            }
            let mut saved = self.prefs.placement(panel);
            saved.maximized = info.maximized.unwrap_or(false);
            saved.fullscreen = info.fullscreen.unwrap_or(false);
            saved
        } else {
            // Viewport rects are in zoomed egui points; persist native logical units.
            let zoom = ctx.zoom_factor();
            let mut normal = info.clone();
            normal.inner_rect = Some(info.inner_rect.unwrap_or_else(|| ctx.viewport_rect()) * zoom);
            normal.outer_rect = info.outer_rect.map(|rect| rect * zoom);
            let Some((captured, decorations)) = capture_placement(&normal, self.monitors()) else {
                return;
            };
            if let Some(mut restore) = self.restore.take() {
                if info.close_requested() {
                    return;
                }
                if restore.pending(ctx, info, &self.plan(decorations)) {
                    self.restore = Some(restore);
                    ctx.request_repaint_after(Duration::from_millis(16));
                    return;
                }
            }
            captured
        };
        if self.prefs.panels.get(panel.key()) != Some(&placement) {
            self.prefs.set_placement(panel, placement);
            self.dirty_since = Some(Instant::now());
        }
        if let Some(since) = self.dirty_since {
            let remaining = GEOMETRY_DEBOUNCE.saturating_sub(since.elapsed());
            if remaining.is_zero() {
                self.prefs_dirty = true;
                self.dirty_since = None;
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
    }
}

impl Restore {
    const WAIT_LIMIT: u8 = 12;

    // Even the last correction gets an observation pass. Don't replace the
    // saved normal rect while waiting for a maximize/fullscreen acknowledgement.
    fn pending(
        &mut self,
        ctx: &egui::Context,
        info: &egui::ViewportInfo,
        plan: &WindowPlan,
    ) -> bool {
        if self.flag_waits > 0 {
            self.flag_waits += 1;
            return self.flag_waits <= Self::WAIT_LIMIT;
        }
        if self.correct(ctx, info, plan) {
            return true;
        }
        if !self.launch || !(plan.fullscreen || plan.maximized) {
            return false;
        }
        self.flag_waits = 1;
        ctx.send_viewport_cmd(if plan.fullscreen {
            ViewportCommand::Fullscreen(true)
        } else {
            ViewportCommand::Maximized(true)
        });
        true
    }

    // A move can itself change DPI. Wait for the receiving monitor's actual
    // scale and decorations before sizing and then maximizing the window.
    fn correct(
        &mut self,
        ctx: &egui::Context,
        info: &egui::ViewportInfo,
        plan: &WindowPlan,
    ) -> bool {
        // Reserve the last command for size even if the compositor refuses moves.
        if self.corrections >= 4 {
            return false;
        }
        if let (Some(pos), Some(outer)) = (plan.position, info.outer_rect) {
            let target = plan.receiver_position(pos, ctx.pixels_per_point());
            if outer.min.distance(target) > 1.5 && self.corrections < 3 {
                self.corrections += 1;
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target));
                return true;
            }
            if (info.native_pixels_per_point.unwrap_or(1.) - plan.target_scale).abs() > 0.01
                && self.dpi_waits < Self::WAIT_LIMIT
            {
                self.dpi_waits += 1;
                return true;
            }
        }
        let size = Vec2::from(plan.inner_size) / ctx.zoom_factor();
        if (info
            .inner_rect
            .unwrap_or_else(|| ctx.viewport_rect())
            .size()
            - size)
            .length()
            > 1.5
        {
            self.corrections += 1;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            return true;
        }
        false
    }
}

const FILES: &[&str] = &[
    "Kick Punchy 01.wav",
    "Snare Crack 02.wav",
    "Hat Closed Tight.wav",
    "Bass Sub Long C.wav",
    "Pad Glass Am.flac",
    "Pluck Neon 120bpm.wav",
    "Vox Chop Hey.wav",
    "Riser Long 8 bars.wav",
    "Atmos Rain Loop.ogg",
];

/// Draws the browser panel.
pub fn browser(ui: &mut Ui, layout: &mut LayoutState, state: &mut DockState, model: &dyn UiModel) {
    let rect = ui.max_rect();
    if state.live.is_some() {
        // An empty folder on startup must not shrink the restored browser.
        ui.take_available_width();
        ui.visuals_mut().weak_text_color = Some(TEXT_DIM);
    }
    ui.painter().rect_filled(rect, 0, PANEL);
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        segmented(
            ui,
            "browser-tabs",
            &mut layout.browser_tab,
            &[
                (BrowserTab::Files, "Files"),
                (BrowserTab::Devices, "Devices"),
                (BrowserTab::Plugins, "Plugins"),
            ],
        );
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        search_field(ui, &mut state.search, "Search", ui.available_width() - 12.0);
    });
    ui.add_space(8.0);
    if layout.browser_tab == BrowserTab::Files
        && let Some(input) = &state.live
    {
        state
            .results
            .show(ui, &input.files, &state.search, &mut state.actions);
        return;
    }
    let q = state.search.to_lowercase();
    let devices = model
        .insertable_devices()
        .into_iter()
        .take(rizz_dsp::available_builtins().count())
        .collect();
    let (items, icon): (Vec<String>, Icon) = match layout.browser_tab {
        BrowserTab::Files => (
            FILES.iter().map(|s| (*s).to_owned()).collect(),
            Icon::FileAudio,
        ),
        BrowserTab::Devices => (devices, Icon::SlidersHorizontal),
        BrowserTab::Plugins => (
            state
                .live
                .iter()
                .flat_map(|input| input.plugins.iter().map(|(n, _)| n.clone()))
                .collect(),
            Icon::Plug,
        ),
    };
    let items: Vec<String> = items
        .into_iter()
        .filter(|s| q.is_empty() || s.to_lowercase().contains(&q))
        .collect();
    if items.is_empty() {
        let r = ui.available_rect_before_wrap();
        let (title, hint) = match (layout.browser_tab, q.is_empty()) {
            (BrowserTab::Plugins, true) => {
                ("No plugins found", "Add CLAP or VST3 folders in Settings")
            }
            (BrowserTab::Files, true) => ("No audio files", "Choose a folder with audio"),
            _ => ("No results", "Try a different search"),
        };
        // A tall device chain can leave too little space for the icon tile.
        if r.height() >= 96.0 {
            toasts::empty_state(ui, r, icon, title, hint);
        } else if r.height() >= 24.0 {
            ui.centered_and_justified(|ui| ui.label(hint));
        }
        return;
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for name in items {
                let enabled = layout.browser_tab != BrowserTab::Plugins
                    || state
                        .live
                        .iter()
                        .any(|d| d.plugins.iter().any(|(n, ok)| *ok && *n == name));
                if browser_row(ui, icon, &name, enabled) && icon != Icon::FileAudio {
                    state.actions.push(DockAction::Insert(name));
                }
            }
        });
}

fn browser_row(ui: &mut Ui, icon: Icon, path: &str, enabled: bool) -> bool {
    let name = if icon == Icon::FileAudio {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    } else {
        path
    };
    let w = ui.available_width();
    let sense = if !enabled {
        Sense::hover()
    } else if icon == Icon::FileAudio {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), sense);
    let n = name.to_owned();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, enabled, &n));
    // Files can be dragged onto the arrange timeline (R-UI-02); the arrange
    // view accepts the drop and emits `ModelAction::ImportFiles`.
    if icon == Icon::FileAudio {
        resp.dnd_set_drag_payload(FileDragPayload {
            path: path.to_owned(),
        });
    }
    let r = rect.shrink2(Vec2::new(8.0, 1.0));
    let hover = theme::animate_bool(ui.ctx(), resp.id.with("h"), enabled && resp.hovered());
    if hover > 0.0 {
        ui.painter().rect_filled(
            r,
            RADIUS_CONTROL,
            Color32::from_white_alpha((hover * 10.0) as u8),
        );
    }
    if resp.has_focus() {
        theme::paint_focus_ring(ui.painter(), r, RADIUS_CONTROL);
    }
    icon.paint(
        ui,
        Rect::from_center_size(Pos2::new(r.left() + 16.0, r.center().y), Vec2::splat(14.0)),
        14.0,
        lerp_color(TEXT_DIM, ACCENT_A, hover),
    );
    ui.painter().with_clip_rect(r).text(
        Pos2::new(r.left() + 34.0, r.center().y),
        Align2::LEFT_CENTER,
        name,
        theme::body(theme::FONT_BODY),
        if enabled { TEXT } else { TEXT_DIM },
    );
    if !enabled {
        resp.on_hover_text("Not supported yet");
        return false;
    }
    resp.on_hover_text(path).clicked()
}

/// A search text field with a leading icon.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(60.0), 30.0), Sense::hover());
    ui.painter().rect(
        rect,
        RADIUS_CONTROL,
        BG,
        Stroke::new(1.0, STROKE),
        StrokeKind::Inside,
    );
    Icon::Search.paint(
        ui,
        Rect::from_center_size(
            Pos2::new(rect.left() + 15.0, rect.center().y),
            Vec2::splat(14.0),
        ),
        14.0,
        TEXT_DIM,
    );
    let can_clear = !text.is_empty() && rect.width() >= 112.;
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + 28.0, rect.top() + 2.0),
        Pos2::new(
            rect.right() - if can_clear { 30. } else { 6. },
            rect.bottom() - 2.0,
        ),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    let r = child.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .frame(egui::Frame::NONE)
            .desired_width(inner.width())
            .min_size(inner.size())
            .align(egui::Align2::LEFT_CENTER),
    );
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_label("Search browser"));
    if can_clear {
        let clear = ui
            .place(
                Rect::from_center_size(rect.right_center() - Vec2::new(15., 0.), Vec2::splat(24.)),
                egui::Button::image(Icon::X.image(14., TEXT)).frame(false),
            )
            .on_hover_text("Clear search");
        ui.ctx()
            .accesskit_node_builder(clear.id, |n| n.set_label("Clear search"));
        if clear.clicked() {
            text.clear();
            r.request_focus();
        }
    }
    if r.has_focus() {
        theme::paint_focus_ring(ui.painter(), rect, RADIUS_CONTROL);
    }
    r
}

/// Draws the bottom dock (tab header plus mixer or devices).
pub fn bottom_dock(
    ui: &mut Ui,
    layout: &mut LayoutState,
    state: &mut DockState,
    model: &dyn UiModel,
    intents: &mut Intents,
) {
    let rect = ui.max_rect();
    if state.live.is_some() || layout.dock_tab == DockTab::Mixer {
        // Keep the user's dock height through empty → populated projections.
        // Shrinking to content leaves the fader readout underneath M/S.
        ui.take_available_height();
        ui.visuals_mut().weak_text_color = Some(TEXT_DIM);
    }
    ui.painter().rect_filled(rect, 0, PANEL);
    ui.painter().hline(
        rect.x_range(),
        theme::snap(ui.painter(), rect.top() + 0.5),
        Stroke::new(1.0, STROKE),
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        segmented(
            ui,
            "dock-tabs",
            &mut layout.dock_tab,
            &[(DockTab::Mixer, "Mixer"), (DockTab::Devices, "Devices")],
        );
        ui.add_space(8.0);
        if layout.dock_tab == DockTab::Mixer {
            if state.mixer_window.detached {
                state.full_mixer = false;
            } else {
                if ui
                    .add(egui::Button::new("Pop out").min_size(Vec2::new(0., 26.)))
                    .on_hover_text(mixer_toggle_hint("Open the mixer in its own window"))
                    .clicked()
                {
                    intents.command(CommandId::ToggleMixerWindow);
                }
                state.mixer_view.toolbar(ui, &mut state.full_mixer);
                let mut detached_on_launch = state.mixer_window.prefs.open_mixer_detached_on_launch;
                if ui
                    .checkbox(&mut detached_on_launch, "Open mixer detached on launch")
                    .changed()
                {
                    state.mixer_window.prefs.open_mixer_detached_on_launch = detached_on_launch;
                    state.mixer_window.prefs_dirty = true;
                }
            }
        } else {
            state.full_mixer = false;
        }
        if layout.dock_tab == DockTab::Devices
            && let Some(input) = &state.live
        {
            let selected = model.selection();
            let owner = egui::ComboBox::from_id_salt("chain-owner")
                .selected_text(input.chain.owner_name.as_deref().unwrap_or("Master"))
                .show_ui(ui, |ui| {
                    for (id, name) in model
                        .doc()
                        .tracks
                        .iter()
                        .map(|t| (Some(t.id), t.name.as_str()))
                        .chain([(None, "Master")])
                    {
                        if ui.selectable_label(selected.track == id, name).clicked() {
                            intents.action(ModelAction::Select(crate::model::Selection {
                                track: id,
                                clips: vec![],
                            }));
                        }
                    }
                });
            ui.ctx()
                .accesskit_node_builder(owner.response.id, |n| n.set_label("Device chain target"));
            ui.menu_button("FX chains", |ui| {
                ui.label("Append factory effects");
                for entries in rizz_dsp::chains::FACTORY.chunk_by(|a, b| a.0 == b.0) {
                    ui.menu_button(entries[0].0, |ui| {
                        for &(_, name, stages) in entries {
                            if ui
                                .button(name)
                                .on_hover_text(
                                    stages
                                        .iter()
                                        .map(|s| s.0.label())
                                        .collect::<Vec<_>>()
                                        .join(" → "),
                                )
                                .clicked()
                            {
                                state
                                    .actions
                                    .push(DockAction::Chain(ChainAction::Factory(name)));
                                ui.close();
                            }
                        }
                    });
                }
                ui.separator();
                for (label, action) in [
                    ("Copy chain", ChainAction::Copy(None)),
                    ("Paste effects", ChainAction::Paste),
                    ("Save chain…", ChainAction::Save),
                    ("Load chain…", ChainAction::Load),
                ] {
                    if ui.button(label).clicked() {
                        state.actions.push(DockAction::Chain(action));
                        ui.close();
                    }
                }
            });
            if ui.button("Plugin controls").clicked() {
                state.actions.push(DockAction::PluginControls);
            }
        } else if layout.dock_tab == DockTab::Devices
            && let Some(t) = model.doc().tracks.first()
        {
            ui.label(
                egui::RichText::new(format!("Track: {}", t.name))
                    .font(theme::body(theme::FONT_SMALL))
                    .color(TEXT_DIM),
            );
        }
        if let Some(input) = &state.live {
            use theme::signal;
            let count = model.engine().master_clip_count;
            ui.spacing_mut().item_spacing.x = 6.;
            if ui.available_width() > 310. {
                ui.separator();
                ui.label(signal::hint("Master latency"));
                ui.label(signal::value(format!("{} samples", input.master_latency)));
            }
            let tint = if count == 0 {
                theme::SUCCESS
            } else {
                theme::DANGER
            };
            if ui.available_width() >= 120. {
                signal::tag(ui, &format!("CLIPPING  {count}"), tint)
                    .on_hover_text("Master output clipping count");
            }
            if layout.dock_tab == DockTab::Mixer
                && ui.available_width() > 280.
                && let Some(index) = model
                    .selection()
                    .track
                    .and_then(|id| model.doc().track_index(id))
            {
                ui.separator();
                signal::section(ui, "SELECTED", signal::AQUA);
                let name = &model.doc().tracks[index].name;
                ui.add(egui::Label::new(signal::field(name)).truncate())
                    .on_hover_text(name);
            }
        }
    });
    ui.add_space(8.0);
    match layout.dock_tab {
        DockTab::Mixer => {
            // The tab can switch inside this frame, after the shell's preflight.
            if state.device_view.interrupt_filter() {
                intents.actions.insert(0, ModelAction::EndGesture);
            }
            if state.mixer_window.detached {
                mixer_detached_placeholder(ui, intents);
            } else {
                mixer_panel(ui, state, model, intents);
            }
        }
        DockTab::Devices => device_chain_panel(ui, state, model, intents),
    }
}

fn mixer_toggle_hint(action: &str) -> String {
    match crate::keymap::shortcut_text(CommandId::ToggleMixerWindow) {
        Some(shortcut) => format!("{action} ({shortcut})"),
        None => action.to_owned(),
    }
}

fn mixer_detached_placeholder(ui: &mut Ui, intents: &mut Intents) {
    ui.allocate_ui_with_layout(
        ui.available_size(),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.add_space(28.);
            ui.label(
                egui::RichText::new("Mixer is open in its own window")
                    .font(theme::body(theme::FONT_BODY))
                    .color(TEXT),
            );
            ui.add_space(6.);
            if ui
                .add(egui::Button::new("Bring back").min_size(Vec2::new(0., 28.)))
                .on_hover_text(mixer_toggle_hint("Return the mixer to the dock"))
                .clicked()
            {
                intents.command(CommandId::ToggleMixerWindow);
            }
        },
    );
}

#[test]
fn clearing_a_browser_filter_keeps_typing_in_search() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut h = Harness::builder()
        .with_size(Vec2::new(200., 60.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, query| {
                search_field(ui, query, "Search", 160.);
            },
            String::from("kick"),
        );
    h.run_steps(3);
    h.get_by_label("Clear search").click();
    h.run_steps(3);
    assert!(h.state().is_empty());
    h.event(egui::Event::Text("snare".into()));
    h.run_steps(3);
    assert_eq!(h.state(), "snare");
}

fn meter_data(m: MeterReading) -> StereoMeterData {
    StereoMeterData {
        peak_l: m.peak_l,
        peak_r: m.peak_r,
        rms_l: m.rms_l,
        rms_r: m.rms_r,
    }
}

fn mixer_panel(ui: &mut Ui, state: &mut DockState, model: &dyn UiModel, intents: &mut Intents) {
    let doc = model.doc();
    let selected = model.selection().track.or_else(|| {
        if state.live.is_none() {
            doc.tracks.first().map(|t| t.id)
        } else {
            None
        }
    });
    let data = MixerData {
        tracks: doc
            .tracks
            .iter()
            .enumerate()
            .map(|(index, t)| MixerStripData {
                track_id: t.id,
                name: t.name.clone(),
                color: t.color,
                volume_db: t.volume_db,
                pan: t.pan,
                mute: t.mute,
                solo: t.solo,
                meter: meter_data(model.track_meter(index)),
                selected: selected == Some(t.id),
            })
            .collect(),
        master: MasterStripData {
            volume_db: doc.master_volume_db,
            meter: meter_data(model.master_meter()),
        },
    };

    let reduction = &mut state.mixer_view.reduction;
    reduction.clear();
    for (channel, devices) in doc
        .tracks
        .iter()
        .map(|t| (Some(t.id), &t.devices))
        .chain([(None, &doc.master_devices)])
    {
        let max = devices
            .iter()
            .filter(|d| d.enabled)
            .filter_map(|d| state.compressor_readings.get(&d.id))
            .map(|r| r.gain_reduction_db)
            .filter(|v| v.is_finite() && *v >= 0.)
            .reduce(f32::max);
        if let Some(db) = max {
            reduction.insert(channel, db);
        }
    }
    let actions = if crate::vm::mixer::layout::Layout::enabled(
        state.mixer_window.detached,
        ui.available_width(),
        ui.available_height(),
    ) {
        let size = &mut state.mixer_window.prefs.mixer_strip_size;
        let before = *size;
        let edits = state.mixer_view.show_detached(ui, &data, &doc.tracks, size);
        state.mixer_window.prefs_dirty |= before != *size;
        edits
    } else {
        state.mixer_view.show(ui, &data)
    };
    if !ui.is_enabled() {
        return;
    }
    for action in actions {
        match action {
            MixerAction::SelectMaster => {
                intents.action(ModelAction::Select(crate::model::Selection::default()))
            }
            MixerAction::SelectTrack(track) => {
                intents.action(ModelAction::Select(crate::model::Selection {
                    track: Some(track),
                    clips: vec![],
                }));
            }
            MixerAction::Command(cmd) => intents.action(ModelAction::Edit(cmd)),
            MixerAction::BeginGesture(label) => {
                state.mixer_window.gesture_window = Some(state.mixer_window.detached);
                intents.action(ModelAction::BeginGesture(label));
            }
            MixerAction::EndGesture => {
                if state.mixer_window.gesture_window.take().is_some() {
                    intents.action(ModelAction::EndGesture);
                }
            }
        }
    }
}

fn device_chain_panel(
    ui: &mut Ui,
    state: &mut DockState,
    model: &dyn UiModel,
    intents: &mut Intents,
) {
    let projection;
    let chain = if let Some(input) = &state.live {
        &input.chain
    } else {
        // Engine-free DocumentController hosts can still edit built-ins.
        let doc = model.doc();
        let track = model
            .selection()
            .track
            .and_then(|id| doc.tracks.iter().find(|t| t.id == id))
            .or_else(|| doc.tracks.first());
        let devices = track.map_or(&doc.master_devices, |t| &t.devices);
        projection = DeviceChainData {
            target: track.map_or(DeviceTarget::Master, |t| DeviceTarget::Track(t.id)),
            owner_name: track.map(|t| t.name.clone()),
            sample_rate: model.engine().sample_rate,
            devices: devices
                .iter()
                .filter_map(|d| {
                    let kind = BuiltinKind::from_label(&d.kind_label)?;
                    let mut card = DeviceCardData::builtin(d.id, kind, &d.params);
                    card.enabled = d.enabled;
                    if let Some(reading) = state.compressor_readings.get(&d.id) {
                        card.compressor = Some(*reading);
                    }
                    Some(card)
                })
                .collect(),
            available_devices: rizz_dsp::available_builtins()
                .map(DevicePickerEntry::builtin)
                .collect(),
        };
        &projection
    };
    let strip = match chain.target {
        DeviceTarget::Track(id) => state.mixer_view.strips.get(&id),
        DeviceTarget::Master => None,
    };
    let (actions, binding) = state.device_view.show_routed(ui, chain, strip);
    if let Some(intent) = binding {
        state.mixer_view.routing_edit = Some(RoutingEdit::Intent(intent));
    }
    for action in actions {
        match action {
            DeviceChainAction::Command(cmd) => intents.action(ModelAction::Edit(cmd)),
            DeviceChainAction::BeginGesture(label) => {
                intents.action(ModelAction::BeginGesture(label))
            }
            DeviceChainAction::EndGesture => intents.action(ModelAction::EndGesture),
            DeviceChainAction::ShowPresets(id) => state.actions.push(DockAction::Presets(id)),
            DeviceChainAction::Copy(id) => state
                .actions
                .push(DockAction::Chain(ChainAction::Copy(Some(id)))),
        }
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use crate::app_shell::detached::PanelPlacement;

    #[test]
    fn delayed_dpi_and_timeout_still_size_then_maximize_and_keep_normal_rect() {
        for timeout in [false, true] {
            let ctx = egui::Context::default();
            let panel = DetachablePanel::Mixer;
            let saved = PanelPlacement {
                monitor_name: Some("Side".into()),
                origin: Some([0., 0.]),
                inner_size: [800., 400.],
                maximized: !timeout,
                fullscreen: timeout,
                ..Default::default()
            };
            let mut state = MixerWindowState {
                absolute_placement: true,
                displays: vec![Display {
                    name: saved.monitor_name.clone(),
                    bounds: [1920., 0., 1920., 1080.],
                    work: [1920., 0., 1920., 1040.],
                    scale: 1.5,
                }],
                restore: Some(Restore {
                    launch: true,
                    ..Default::default()
                }),
                ..Default::default()
            };
            state.prefs.set_placement(panel, saved.clone());
            let mut resized = false;
            let mut flagged = None;
            for frame in 0..30 {
                let scale = if frame < 9 || timeout { 1. } else { 1.5 };
                let x = if frame < 3 { 0. } else { 1920. / scale };
                let acknowledged = flagged.is_some_and(|sent: i32| frame >= sent + 3);
                let size = if resized && !timeout && !acknowledged {
                    [800., 400.]
                } else {
                    [1200., 600.]
                };
                let rect = Rect::from_min_size(Pos2::new(x, 0.), Vec2::from(size));
                let mut raw = egui::RawInput::default();
                let info = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
                info.native_pixels_per_point = Some(scale);
                info.inner_rect = Some(rect);
                info.outer_rect = Some(rect);
                info.maximized = Some(acknowledged && !timeout);
                info.fullscreen = Some(acknowledged && timeout);
                let info = info.clone();
                let mut out = ctx.run_ui(raw, |_| state.observe(&ctx, &info));
                // This headless test inspects viewport commands without a renderer.
                out.textures_delta.clear();
                for cmd in &out.viewport_output[&egui::ViewportId::ROOT].commands {
                    match cmd {
                        ViewportCommand::InnerSize(v) => {
                            assert!(flagged.is_none() && frame >= 9);
                            assert_eq!(*v, Vec2::new(800., 400.));
                            resized = true;
                        }
                        ViewportCommand::Maximized(true) | ViewportCommand::Fullscreen(true) => {
                            assert!(resized && flagged.is_none());
                            assert_eq!(matches!(cmd, ViewportCommand::Fullscreen(true)), timeout);
                            flagged = Some(frame);
                        }
                        _ => {}
                    }
                }
                assert_eq!(state.prefs.placement(panel), saved);
            }
            assert!(flagged.is_some() && state.restore.is_none());
        }
    }
}
