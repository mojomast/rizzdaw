//! Studio host adapter for the shared searchable surface picker (UIW27,
//! #163). The picker only emits typed open/focus intents; this module supplies
//! the real Studio surfaces with honest facts, and executes those intents
//! through the existing workspace/float paths — no parallel window manager,
//! no duplicate editor instance, no document edit.
//!
//! Mounted from `workspace.rs` (Compose menu item, wide-layout toolbar control
//! and Ctrl+Shift+P). The native float titles live in `float.rs`; shared
//! workspace hooks are intentionally small and isolated so the integration
//! owner can review this boundary without a parallel window manager.

use super::{Panel, Studio};
use crate::design::{CAPTION, LABEL};
use crate::float::{self, Panel as FloatPanel};
use crate::layout::BottomTab;
use crate::workspace_ui::surface_picker::{
    self as picker, Destination, SurfaceEntry, SurfacePickerHost, SurfacePickerIntent,
    SurfacePickerModel, SurfacePickerUi, SurfaceStatus,
};
use rune::{Cx, El, Key, ScrollSpec, Tx, col, row, text};

#[cfg(test)]
#[path = "catalogue_tests.rs"]
mod tests;

pub(super) const TRIGGER: &str = "compose-panels";
const MENU_TRIGGER: &str = "wui-menu-compose";
const POPUP: &str = "compose-panels-popup";
const BUSY: &str = "Finish or discard the automation pass first";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Origin {
    Toolbar,
    Menu,
    Shortcut,
}

#[derive(Clone)]
struct Invoker {
    origin: Origin,
    return_focus: Option<String>,
}

struct Open {
    model: SurfacePickerModel,
    session: rizz_core::ProjectId,
    invoker: Invoker,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Compose(Panel),
    Float(FloatPanel),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Request {
    Open(Destination),
    Focus,
}

struct Pending {
    target: Target,
    request: Request,
}

#[derive(Default)]
pub(super) struct State {
    ui: SurfacePickerUi,
    open: Option<Open>,
    pending: Option<Pending>,
    pending_return: Option<Invoker>,
    generation: u64,
}

impl State {
    pub(super) fn visible(&self) -> bool {
        self.open.is_some()
    }

    fn owns(&self, session: rizz_core::ProjectId, generation: u64) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.session == session && open.model.revision == generation)
    }

    /// Drop transient picker state without moving focus (window blur,
    /// project replacement, or leaving Compose through another control).
    pub(super) fn cancel(&mut self) -> bool {
        let mut had = self.open.take().is_some();
        if self.pending.take().is_some() {
            had = true;
        }
        if self.pending_return.take().is_some() {
            had = true;
        }
        self.ui = SurfacePickerUi::default();
        had
    }
}

/// Open the Studio panel catalogue from the chrome. Returns false when the
/// workspace is hidden or another modal/text owner already holds the input.
pub(super) fn open(s: &mut Studio, origin: Origin, return_focus: Option<String>) -> bool {
    if !super::active(s)
        || super::menu_open(s)
        || s.prompt.is_some()
        || s.project_path.active()
        || s.commands.is_open()
        || s.menus.is_open()
        || s.dock.modal()
        || s.link.open
        || s.tour.is_some()
        || s.forge.replace.is_some()
        || s.welcome.is_some()
        || s.workspace.lower.previewing()
        || s.workspace.dragging.is_some()
    {
        return false;
    }
    // Retires any panel-local gesture or overflow selection before the modal
    // picker takes the keyboard; the same reset tab activation performs.
    super::interrupt(s);
    let generation = s.workspace.catalogue.generation.wrapping_add(1);
    s.workspace.catalogue.generation = generation;
    let model = model_for(s, format!("panels-{generation}"), generation);
    let return_focus = match origin {
        Origin::Toolbar => Some(TRIGGER.to_owned()),
        Origin::Menu => Some(MENU_TRIGGER.to_owned()),
        Origin::Shortcut => return_focus,
    };
    s.workspace.catalogue.ui = SurfacePickerUi::default();
    s.workspace.catalogue.pending = None;
    s.workspace.catalogue.pending_return = None;
    s.workspace.catalogue.open = Some(Open {
        model,
        session: s.session_id,
        invoker: Invoker {
            origin,
            return_focus,
        },
    });
    true
}

/// Advance picker transactions on the main poll. Compose activation and
/// native float window operations need `Tx`, which `emit_surface_picker`
/// deliberately does not receive; the typed intent waits here for one poll.
pub(super) fn sync(s: &mut Studio, tx: &mut Tx) -> bool {
    let mut changed = false;
    let stale = s
        .workspace
        .catalogue
        .open
        .as_ref()
        .is_some_and(|open| open.session != s.session_id);
    if stale {
        s.workspace.catalogue.cancel();
        changed = true;
    }
    if let Some(pending) = s.workspace.catalogue.pending.take() {
        execute(s, tx, pending);
        changed = true;
    }
    if let Some(invoker) = s.workspace.catalogue.pending_return.take() {
        restore_focus(tx, invoker);
        tx.instant();
        changed = true;
    }
    changed
}

/// Escape closes the picker and restores focus to the control that opened
/// it. Called both from the popup key preview and the Studio root Escape
/// handler, so a focused search field cannot strand the modal.
pub(super) fn dismiss_current(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(open) = s.workspace.catalogue.open.take() else {
        return false;
    };
    s.workspace.catalogue.ui = SurfacePickerUi::default();
    s.workspace.catalogue.pending = None;
    restore_focus(tx, open.invoker);
    tx.instant();
    true
}

fn dismiss_if(s: &mut Studio, tx: &mut Tx, session: rizz_core::ProjectId, generation: u64) -> bool {
    if !s.workspace.catalogue.owns(session, generation) {
        return false;
    }
    dismiss_current(s, tx)
}

fn emit(s: &mut Studio, intent: SurfacePickerIntent) {
    let (picker_key, surface_id, destination, gesture_id) = match intent {
        SurfacePickerIntent::OpenPanel {
            picker,
            surface,
            destination,
            gesture_id,
        } => (picker, surface, Some(destination), gesture_id),
        SurfacePickerIntent::FocusPanel {
            picker,
            surface,
            gesture_id,
        } => (picker, surface, None, gesture_id),
    };
    let resolved = {
        let Some(open) = s.workspace.catalogue.open.as_ref() else {
            return;
        };
        if !super::active(s)
            || open.session != s.session_id
            || open.model.key != picker_key
            || s.workspace.catalogue.ui.gesture_seq != gesture_id
        {
            return;
        }
        let Some(entry) = open
            .model
            .surfaces
            .iter()
            .find(|entry| entry.surface_id == surface_id)
        else {
            return;
        };
        let request = match destination {
            Some(destination) => Request::Open(destination),
            None => Request::Focus,
        };
        let supported = match &entry.status {
            SurfaceStatus::Disabled(_) | SurfaceStatus::OpenFocused => false,
            SurfaceStatus::OpenUnfocused => request == Request::Focus,
            SurfaceStatus::Closed => match request {
                Request::Open(destination) => entry.destinations.contains(&destination),
                Request::Focus => false,
            },
        };
        if !supported {
            return;
        }
        let Some(target) = target_of(&surface_id) else {
            return;
        };
        (target, request)
    };
    // The intent is authentic: close the picker and hand one request to the
    // next poll, where a `Tx` is available for focus and native windows.
    if s.workspace.catalogue.open.take().is_none() {
        return;
    }
    s.workspace.catalogue.ui = SurfacePickerUi::default();
    s.workspace.catalogue.pending = Some(Pending {
        target: resolved.0,
        request: resolved.1,
    });
}

fn already_focused(s: &mut Studio) {
    let Some(open) = s.workspace.catalogue.open.take() else {
        return;
    };
    s.workspace.catalogue.ui = SurfacePickerUi::default();
    s.workspace.catalogue.pending = None;
    s.workspace.catalogue.pending_return = Some(open.invoker);
}

fn target_of(id: &str) -> Option<Target> {
    if let Some(panel) = Panel::from_key(id) {
        return Some(Target::Compose(panel));
    }
    if id == Panel::Forge.key() {
        return Some(Target::Compose(Panel::Forge));
    }
    FloatPanel::all()
        .into_iter()
        .find(|panel| panel.key() == id)
        .map(Target::Float)
}

fn execute(s: &mut Studio, tx: &mut Tx, pending: Pending) {
    match pending.target {
        Target::Compose(panel) => show_compose(s, tx, panel),
        Target::Float(panel) => match pending.request {
            Request::Focus if panel.floated(s) => float::float(s, panel, tx),
            Request::Focus => open_docked(s, tx, panel),
            Request::Open(Destination::Float) => float::float(s, panel, tx),
            Request::Open(_) => open_docked(s, tx, panel),
        },
    }
}

fn show_compose(s: &mut Studio, tx: &mut Tx, panel: Panel) {
    if !super::active(s) {
        return;
    }
    if s.automation.active() && panel != Panel::Automation {
        s.notice = BUSY.into();
        return;
    }
    super::show(s, panel, false);
    match panel {
        Panel::Forge => tx.focus_when_shown("compose-forge", true),
        // Sounds activation deliberately hands focus to its search field in
        // the poll's mounted-panel block, exactly like clicking its tab.
        Panel::Sounds => {}
        _ => tx.focus_when_shown(format!("wui-tab-{}", panel.key()), true),
    }
    tx.instant();
}

fn open_docked(s: &mut Studio, tx: &mut Tx, panel: FloatPanel) {
    match panel {
        FloatPanel::Mixer => open_bottom(s, tx, BottomTab::Mixer),
        FloatPanel::Devices => open_bottom(s, tx, BottomTab::Devices),
        FloatPanel::Browser => {
            if s.layout.browser_open && !s.layout.float_browser {
                tx.focus_when_shown("browser-search", true);
                tx.instant();
            } else {
                s.toggle_browser(tx);
            }
        }
        FloatPanel::Editor => {
            if super::can_leave(s) {
                s.workspace.enabled = false;
                s.workspace.solo = None;
                tx.focus_when_shown("bottom-tabs", true);
                tx.instant();
            }
        }
    }
}

fn open_bottom(s: &mut Studio, tx: &mut Tx, tab: BottomTab) {
    if s.automation.active() {
        s.notice = BUSY.into();
        return;
    }
    crate::bottom::select(s, tab);
    tx.focus_when_shown("bottom-tabs", true);
    tx.instant();
}

fn restore_focus(tx: &mut Tx, invoker: Invoker) {
    match invoker.origin {
        Origin::Menu => tx.focus_when_shown(MENU_TRIGGER, true),
        Origin::Toolbar => {
            tx.read_layout(TRIGGER, |_: &mut Studio, rect, tx| {
                let target = if rect.is_some() {
                    TRIGGER
                } else {
                    MENU_TRIGGER
                };
                tx.focus_when_shown(target, true);
            });
        }
        Origin::Shortcut => {
            let Some(previous) = invoker.return_focus else {
                tx.focus_when_shown(MENU_TRIGGER, true);
                return;
            };
            if previous == MENU_TRIGGER {
                tx.focus_when_shown(MENU_TRIGGER, true);
                return;
            }
            let probe = previous.clone();
            tx.read_layout(&probe, move |_: &mut Studio, rect, tx| {
                let target = if rect.is_some() {
                    previous.clone()
                } else {
                    MENU_TRIGGER.to_owned()
                };
                tx.focus_when_shown(target, true);
            });
        }
    }
}

fn model_for(s: &Studio, key: String, revision: u64) -> SurfacePickerModel {
    let mut surfaces = Vec::new();
    for panel in Panel::EDITORS.iter().copied().chain([Panel::Forge]) {
        surfaces.push(compose_entry(s, panel));
    }
    for panel in FloatPanel::all() {
        surfaces.push(float_entry(s, panel));
    }
    SurfacePickerModel {
        key,
        surfaces,
        revision,
    }
}

fn compose_entry(s: &Studio, panel: Panel) -> SurfaceEntry {
    let blocked = s.automation.active() && panel != Panel::Automation;
    let focused = if panel == Panel::Forge {
        s.workspace.solo == Some(Panel::Forge)
    } else {
        s.workspace.solo == Some(panel)
            || (s.workspace.solo.is_none() && s.workspace.lower.left() == panel)
    };
    let open = super::mounted(s, panel);
    let status = if blocked {
        SurfaceStatus::Disabled(BUSY.into())
    } else if focused {
        SurfaceStatus::OpenFocused
    } else if open {
        SurfaceStatus::OpenUnfocused
    } else {
        SurfaceStatus::Closed
    };
    let focuses_existing = matches!(&status, SurfaceStatus::OpenUnfocused);
    let (category, aliases) = panel_meta(panel);
    SurfaceEntry {
        surface_id: panel.key().into(),
        title: panel.title().into(),
        status,
        destinations: vec![Destination::ExistingGroup],
        aliases,
        category: Some(category.into()),
        focuses_existing,
    }
}

fn float_entry(s: &Studio, panel: FloatPanel) -> SurfaceEntry {
    let floated = panel.floated(s);
    let (category, aliases) = float_meta(panel);
    let (status, destinations) = match panel {
        FloatPanel::Mixer | FloatPanel::Devices => {
            if floated {
                (SurfaceStatus::OpenUnfocused, vec![Destination::Float])
            } else if s.automation.active() {
                // An active automation pass owns the Compose workspace, but
                // detaching the native panel never leaves the pass.
                (SurfaceStatus::Closed, vec![Destination::Float])
            } else {
                (
                    SurfaceStatus::Closed,
                    vec![Destination::ExistingGroup, Destination::Float],
                )
            }
        }
        FloatPanel::Browser => {
            if floated {
                (SurfaceStatus::OpenUnfocused, vec![Destination::Float])
            } else if s.layout.browser_open {
                // Already open in the dock: the shared reducer treats an open
                // surface as a focus request, so only the honest focus
                // destination is offered.
                (
                    SurfaceStatus::OpenUnfocused,
                    vec![Destination::ExistingGroup],
                )
            } else {
                (
                    SurfaceStatus::Closed,
                    vec![Destination::ExistingGroup, Destination::Float],
                )
            }
        }
        FloatPanel::Editor => {
            if floated {
                (SurfaceStatus::OpenUnfocused, vec![Destination::Float])
            } else if s.automation.active() {
                (
                    SurfaceStatus::Disabled(BUSY.into()),
                    vec![Destination::ExistingGroup, Destination::Float],
                )
            } else {
                (
                    SurfaceStatus::Closed,
                    vec![Destination::ExistingGroup, Destination::Float],
                )
            }
        }
    };
    let focuses_existing = matches!(&status, SurfaceStatus::OpenUnfocused);
    SurfaceEntry {
        surface_id: panel.key().into(),
        title: panel.catalogue_title().into(),
        status,
        destinations,
        aliases,
        category: Some(category.into()),
        focuses_existing,
    }
}

fn panel_meta(panel: Panel) -> (&'static str, Vec<String>) {
    let (category, aliases): (&'static str, &[&str]) = match panel {
        Panel::Notes => (
            "Sequencing",
            &["Notes", "Piano", "MIDI", "Sequencer", "Key editor"],
        ),
        Panel::Automation => (
            "Editing",
            &[
                "Auto",
                "Curves",
                "Envelopes",
                "Lanes",
                "Parameter automation",
            ],
        ),
        Panel::Equalizer => ("Mixing", &["Equalizer", "Equaliser", "Tone", "Filter"]),
        Panel::Precision => (
            "Instrument",
            &["Precision", "Envelope 1", "ADSR", "Envelope", "Env1"],
        ),
        Panel::Grains => ("Audio", &["Grains", "Granular", "Grain", "Sampler"]),
        #[cfg(feature = "manifold-experimental")]
        Panel::Pattern => (
            "Sequencing",
            &["Patterns", "Sequencer", "Step editor", "Steps"],
        ),
        #[cfg(feature = "manifold-experimental")]
        Panel::Strings => (
            "Instrument",
            &[
                "Plucked Strings",
                "Plucked",
                "String Machine",
                "Native Part",
                "Pluck",
            ],
        ),
        Panel::Routing => (
            "Mixing",
            &[
                "Routing",
                "Mixer routing",
                "Signal flow",
                "Sends",
                "Buses",
                "Mixer map",
            ],
        ),
        Panel::Oscillator => ("Instrument", &["Oscillator", "Osc", "Wave", "Waveform"]),
        Panel::Audio => (
            "Audio",
            &["Audio clip", "Waveform", "Clip editor", "Sample"],
        ),
        Panel::Sounds => (
            "Library",
            &["Sound library", "Discovery", "Presets", "Instruments"],
        ),
        Panel::Drums => (
            "Sequencing",
            &["Drum Rack", "Drum machine", "Kit", "Pads", "Beat", "Steps"],
        ),
        Panel::Forge => (
            "Instrument",
            &[
                "Synth",
                "Synthesizer",
                "Rack",
                "Sound design",
                "Patch",
                "Gold Finch",
            ],
        ),
    };
    (
        category,
        aliases.iter().map(|alias| (*alias).to_owned()).collect(),
    )
}

fn float_meta(panel: FloatPanel) -> (&'static str, Vec<String>) {
    let (category, aliases): (&'static str, &[&str]) = match panel {
        FloatPanel::Mixer => (
            "Mixing",
            &["Mix", "Console", "Channels", "Faders", "Strips"],
        ),
        FloatPanel::Devices => (
            "Mixing",
            &["Effects", "FX", "Rack", "Pedals", "Inserts", "Plugins"],
        ),
        FloatPanel::Editor => (
            "Editing",
            &[
                "Editor",
                "Single editor",
                "Bottom editor",
                "Classic editor",
                "Track editor",
            ],
        ),
        FloatPanel::Browser => (
            "Library",
            &[
                "Media browser",
                "Files",
                "Project browser",
                "Media",
                "Assets",
            ],
        ),
    };
    (
        category,
        aliases.iter().map(|alias| (*alias).to_owned()).collect(),
    )
}

impl SurfacePickerHost for Studio {
    fn surface_picker_ui(&self) -> &SurfacePickerUi {
        &self.workspace.catalogue.ui
    }

    fn surface_picker_ui_mut(&mut self) -> &mut SurfacePickerUi {
        &mut self.workspace.catalogue.ui
    }

    fn surface_picker_model(&self, key: &str) -> Option<&SurfacePickerModel> {
        let open = self.workspace.catalogue.open.as_ref()?;
        (super::active(self) && open.session == self.session_id && open.model.key == key)
            .then_some(&open.model)
    }

    fn emit_surface_picker(&mut self, intent: SurfacePickerIntent) {
        emit(self, intent);
    }

    fn surface_picker_already_focused(&mut self) {
        already_focused(self);
    }
}

pub(super) fn overlay(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32, bar: f32) -> El {
    let t = s.direction().tokens();
    let Some(open) = s.workspace.catalogue.open.as_ref() else {
        return col();
    };
    let model = &open.model;
    let generation = model.revision;
    let session = open.session;
    let key = model.key.clone();
    let search = format!("wui-sp-{key}-search");
    let width = (w - 16.).clamp(240., 560.);
    let available = (h - bar - 8.).max(1.);
    let height = available.min(380.);
    let x = ((w - width) * 0.5).max(0.);
    let y = bar + 4.;
    let view_el = picker::view::<Studio>(s, cx, t, model).on_mount(move |s: &mut Studio, tx| {
        if s.workspace.catalogue.owns(session, generation) {
            tx.focus_when_shown(search.clone(), true);
        }
    });
    col()
        .key(POPUP)
        .role("dialog")
        .label("Find panel")
        .a11y_modal()
        .modal_tx(true, move |s: &mut Studio, tx| {
            let _ = dismiss_if(s, tx, session, generation);
        })
        .size(width, height)
        .absolute(x, y)
        .padding(10.)
        .gap(4.)
        .fill(t.panel)
        .border(1., t.stroke)
        .radius(6.)
        .scroll(ScrollSpec::default())
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.key == Key::Escape {
                return dismiss_if(s, tx, session, generation);
            }
            false
        })
        .child(
            row()
                .key("compose-panels-heading")
                .w_full()
                .h(22.)
                .center_y()
                .child(
                    text("Find a panel")
                        .font(LABEL)
                        .color(t.text)
                        .key("compose-panels-title"),
                ),
        )
        .child(
            text("Type a name or alias · ↑↓ choose · ←→ destination · Enter open · Esc close")
                .font(CAPTION)
                .color(t.secondary)
                .key("compose-panels-hint")
                .wrap(),
        )
        .child(view_el)
}
