use super::{Saved, Studio, library::Library};
use crate::workspace::{active, can_leave};
use crate::workspace_ui::preset_switcher::{
    self as ui, PresetEntry, PresetIntent, PresetKind, PresetSwitcherHost, PresetSwitcherModel,
    PresetSwitcherUi,
};
use rune::{Align, Cx, El, Key, ScrollSpec, Side, Tx, col, row, text};

const TRIGGER: &str = "wui-menu-compose";

#[derive(Default)]
pub(crate) struct State {
    ui: PresetSwitcherUi,
    open: Option<(Library, PresetSwitcherModel)>,
    generation: u64,
    session: Option<rizz_core::ProjectId>,
    focus_panel: bool,
    mixer: bool,
}

impl State {
    pub(crate) fn visible(&self) -> bool {
        self.open.is_some()
    }
    pub(crate) fn dismiss(&mut self) {
        self.open = None;
        self.ui = Default::default();
        self.session = None;
        self.focus_panel = false;
        self.mixer = false;
    }
    fn install(&mut self, library: Library, session: rizz_core::ProjectId) {
        self.generation = self.generation.wrapping_add(1);
        let entries = library
            .factory_names()
            .map(|n| (n, PresetKind::Factory))
            .chain(library.names().map(|n| (n, PresetKind::Custom)))
            .map(|(n, kind)| PresetEntry {
                preset_id: n.into(),
                name: n.into(),
                kind,
            })
            .collect();
        let model = PresetSwitcherModel {
            key: format!("layouts-{}", self.generation),
            presets: entries,
            active: None,
            last_error: None,
            revision: self.generation,
        };
        self.ui = Default::default();
        self.open = Some((library, model));
        self.session = Some(session);
    }

    pub(in crate::workspace) fn applied(&mut self, session: rizz_core::ProjectId, mixer: bool) {
        self.session = Some(session);
        self.focus_panel = !mixer;
        self.mixer = mixer;
    }
}

pub(crate) fn open(s: &mut Studio) {
    if !active(s) || !can_leave(s) {
        return;
    }
    match Library::load(&s.paths.local) {
        Ok(library) => s.workspace.picker.install(library, s.session_id),
        Err(e) => s.notice = format!("Cannot read workspace layouts · {e}"),
    }
}

pub(crate) fn sync(s: &mut Studio, tx: &mut Tx) -> bool {
    if s.workspace
        .picker
        .session
        .is_some_and(|id| id != s.session_id)
    {
        s.workspace.picker.dismiss();
        return true;
    }
    if std::mem::take(&mut s.workspace.picker.mixer) {
        s.workspace.picker.dismiss();
        crate::float::float(s, crate::float::Panel::Mixer, tx);
        return true;
    }
    if s.workspace.picker.focus_panel {
        s.workspace.picker.dismiss();
        let panel = s.workspace.lower.left();
        tx.focus_when_shown(format!("wui-tab-{}", panel.key()), true);
        s.workspace.reveal_pane = Some(panel);
        return true;
    }
    false
}

impl PresetSwitcherHost for Studio {
    fn preset_switcher_ui(&self) -> &PresetSwitcherUi {
        &self.workspace.picker.ui
    }
    fn preset_switcher_ui_mut(&mut self) -> &mut PresetSwitcherUi {
        &mut self.workspace.picker.ui
    }
    fn preset_switcher_model(&self, key: &str) -> Option<&PresetSwitcherModel> {
        let (_, model) = self.workspace.picker.open.as_ref()?;
        (active(self) && self.workspace.picker.session == Some(self.session_id) && model.key == key)
            .then_some(model)
    }
    fn emit_preset_switcher(&mut self, intent: PresetIntent) {
        let switcher = match &intent {
            PresetIntent::Load { switcher, .. }
            | PresetIntent::SaveAs { switcher, .. }
            | PresetIntent::Rename { switcher, .. }
            | PresetIntent::Delete { switcher, .. }
            | PresetIntent::Reset { switcher, .. } => switcher,
        };
        if self.preset_switcher_model(switcher).is_none() || self.automation.active() {
            return;
        }
        let Some((mut lib, mut model)) = self.workspace.picker.open.take() else {
            return;
        };
        let dir = &self.paths.local;
        let result = match intent {
            PresetIntent::Load { ref preset, .. }
                if lib.names().any(|n| n == preset) && lib.ensure_current(dir).is_err() =>
            {
                Err(std::io::Error::other(
                    "Layouts changed or unavailable · refresh the list",
                ))
            }
            PresetIntent::Load { preset, .. } => {
                if let Some((saved, mixer)) = lib.resolve(&preset)
                    && saved.apply(self)
                {
                    self.workspace.picker.applied(self.session_id, mixer);
                    self.notice = format!("{preset} layout loaded");
                    return;
                }
                Err(std::io::Error::other(
                    "Finish the active edit or redock Editor first",
                ))
            }
            PresetIntent::SaveAs { .. }
                if self.workspace.lower.previewing() || self.workspace.dragging.is_some() =>
            {
                Err(std::io::Error::other(
                    "Finish moving or resizing before saving",
                ))
            }
            PresetIntent::SaveAs { name, .. } => lib.create(dir, name, Saved::current(self)),
            PresetIntent::Rename {
                preset, new_name, ..
            } => lib.rename(dir, &preset, new_name),
            PresetIntent::Delete { preset, .. } => lib.delete(dir, &preset),
            PresetIntent::Reset { .. } => Err(std::io::Error::other(
                "Choose a factory layout to reset the editor",
            )),
        };
        match result {
            Ok(()) => self.workspace.picker.install(lib, self.session_id),
            Err(e) => {
                model.last_error = Some(e.to_string());
                self.workspace.picker.open = Some((lib, model));
            }
        }
    }
}

fn close(s: &mut Studio, tx: &mut Tx) {
    s.workspace.picker.dismiss();
    tx.focus(TRIGGER, true);
    tx.instant();
}

fn refresh(s: &mut Studio, key: &str) {
    if s.preset_switcher_model(key).is_none() {
        return;
    }
    let picker = &mut s.workspace.picker;
    match Library::load(&s.paths.local) {
        Ok(lib) => {
            let previous = std::mem::take(&mut picker.ui);
            picker.install(lib, s.session_id);
            picker.ui.save_edit = previous.save_edit;
            picker.ui.search_edit = previous.search_edit;
        }
        Err(e) => {
            if let Some((_, model)) = &mut picker.open {
                model.last_error = Some(e.to_string());
            }
        }
    }
}

pub(crate) fn overlay(s: &Studio, cx: &mut Cx<Studio>, width: f32) -> El {
    let t = s.direction().tokens();
    let Some((_, model)) = &s.workspace.picker.open else {
        return col();
    };
    let backdrop = col()
        .size(4096., 4096.)
        .anchored_backdrop(TRIGGER)
        .on_press(close);
    let key = model.key.clone();
    let search = format!("wui-ps-{key}-search");
    let switcher = ui::view(s, cx, t, model).on_mount(move |s: &mut Studio, tx| {
        if s.preset_switcher_model(&key).is_some() {
            tx.focus_when_shown(search.clone(), true);
        }
    });
    let mut popup = col()
        .key("compose-layout-popup")
        .role("dialog")
        .label("Workspace layouts")
        .a11y_modal()
        .size((width - 16.).clamp(220., 520.), 340.)
        .padding(12.)
        .fill(t.panel)
        .border(1., t.stroke)
        .radius(6.)
        .scroll(ScrollSpec::default())
        .anchored(TRIGGER, Side::Bottom, Align::Start, 2.)
        .anchored_round()
        .on_key_preview(|s: &mut Studio, ev, tx| {
            if ev.key != Key::Escape || s.workspace.picker.ui.pending_confirm.is_some() {
                return false;
            }
            close(s, tx);
            true
        });
    if model.last_error.is_some() {
        let key = model.key.clone();
        popup = popup.child(
            t.interactive(
                row()
                    .key("compose-layout-refresh")
                    .role("button")
                    .label("Refresh layout list")
                    .h(30.)
                    .center()
                    .child(
                        text("Refresh layout list")
                            .font(crate::design::LABEL)
                            .color(t.accent),
                    ),
            )
            .press_on_return()
            .on_press(move |s: &mut Studio| refresh(s, &key)),
        );
    }
    popup = popup.child(switcher);
    col()
        .key("compose-layout-layer")
        .child(backdrop)
        .child(popup)
}
