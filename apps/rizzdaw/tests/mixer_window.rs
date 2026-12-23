//! W1: the mixer's own OS window, embedded fallback and native shortcut scope.

use egui::{Context, RawInput, Ui, ViewportId, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use rizz_ui::app_shell::detached::{DetachablePanel::Mixer, DetachedPreferences};
use rizz_ui::app_shell::{Intents, LayoutState, docks};
use rizz_ui::keymap::CommandId;
use rizz_ui::model::UiModel;
use rizzdaw::RizzApp;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Profile(PathBuf);
impl Profile {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("rizz-w0-{}", rizz_core::ProjectId::new()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn playback(&self, ctx: &Context) -> RizzApp {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
        let mut song: serde_json::Value =
            serde_json::from_slice(&std::fs::read(src.join("Afterglow-Live.rizz.json")).unwrap())
                .unwrap();
        let project = &mut song["project"];
        project["media"].as_array_mut().unwrap().truncate(1);
        std::fs::copy(src.join("break.wav"), self.0.join("break.wav")).unwrap();
        let tracks = project["tracks"].as_array_mut().unwrap();
        tracks.truncate(1);
        let mut track = tracks.pop().unwrap();
        for n in 1..=32 {
            track["name"] = format!("Break {n}").into();
            track["volume_db"] = (-36).into();
            track["id"] = rizz_core::TrackId::new().to_string().into();
            for c in track["clips"].as_array_mut().unwrap() {
                c["id"] = rizz_core::ClipId::new().to_string().into();
            }
            tracks.push(track.clone());
        }
        let path = self.0.join("meter.rizz.json");
        std::fs::write(&path, serde_json::to_vec(&song).unwrap()).unwrap();
        let mut app = RizzApp::null_audio(ctx, &self.0).unwrap();
        app.session.open(path).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while app.session.busy() {
            assert!(Instant::now() < deadline);
            app.session.tick().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(app.session.doc().tracks.len(), 32);
        app.command(CommandId::PlayStop);
        app
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn embedded(check: impl FnOnce(&mut Harness<'_, Option<RizzApp>>)) {
    let profile = Profile::new();
    let mut h = Harness::builder()
        .with_size(vec2(1440., 900.))
        .build_ui_state(
            |ui, app: &mut Option<RizzApp>| {
                ui.ctx().set_embed_viewports(true);
                app.get_or_insert_with(|| RizzApp::null_audio(ui.ctx(), &profile.0).unwrap())
                    .ui(ui);
            },
            None,
        );
    h.run_steps(4);
    h.get_by_label("Pop out").click();
    h.run_steps(4);
    check(&mut h);
}

fn docked(check: impl FnOnce(&mut Harness<'_, Option<RizzApp>>)) {
    let profile = Profile::new();
    let mut h = Harness::builder()
        .with_size(vec2(1440., 900.))
        .build_ui_state(
            |ui, app: &mut Option<RizzApp>| {
                ui.ctx().set_embed_viewports(true);
                app.get_or_insert_with(|| RizzApp::null_audio(ui.ctx(), &profile.0).unwrap())
                    .ui(ui);
            },
            None,
        );
    h.run_steps(4);
    check(&mut h);
}

#[test]
fn detach() {
    embedded(|h| {
        h.get_by_label("Close mixer");
        assert_eq!(h.query_all_by_label("Master output").count(), 1);
        assert_eq!(h.query_all_by_label("Close mixer").count(), 1);
        assert!(h.query_by_label("Pop out").is_none());
        h.get_by_label("Mixer is open in its own window");
        h.get_by_label("Bring back");
    });
}

#[test]
fn close_redocks() {
    embedded(|h| {
        h.get_by_label("Close mixer").click();
        h.run_steps(6);
        h.get_by_label("Pop out");
        assert_eq!(h.query_all_by_label("Master output").count(), 1);
        assert!(h.query_by_label("Bring back").is_none());
        assert!(h.query_by_label("Close mixer").is_none());
        assert!(
            h.state().is_some(),
            "closing the mixer must not close the app"
        );
    });
}

#[test]
fn dock_placeholder() {
    embedded(|h| {
        h.get_by_label("Mixer is open in its own window");
        // The other dock tab remains usable while the mixer is detached.
        // The library also has a Devices tab. Target the one in the dock.
        let mixer_y = h.get_by_label("Mixer").rect().center().y;
        h.query_all_by_label("Devices")
            .find(|tab| tab.rect().y_range().contains(mixer_y))
            .expect("Devices tab on the Mixer row")
            .click();
        h.run_steps(4);
        assert!(
            h.query_by_label("Mixer is open in its own window")
                .is_none()
        );
        h.get_by_label("Mixer").click();
        h.run_steps(4);
        h.get_by_label("Bring back").click();
        h.run_steps(6);
        assert!(h.query_by_label("Close mixer").is_none());
        h.get_by_label("Pop out");
    });
}

#[test]
fn focused_space() {
    embedded(|h| {
        h.get_by_label("Master output").click();
        h.run_steps(2);
        assert!(!h.state().as_ref().unwrap().session.engine().playing);
        for expected in [true, false] {
            h.key_press(egui::Key::Space);
            h.run_steps(2);
            let deadline = Instant::now() + Duration::from_secs(2);
            while h.state().as_ref().unwrap().session.engine().playing != expected {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(3));
                h.step();
            }
        }
    });
}

#[test]
fn keyboard_activation_detaches_and_redocks() {
    docked(|h| {
        let button = h.get_by_label("Pop out");
        button.focus();
        h.run_steps(1);
        assert!(h.get_by_label("Pop out").is_focused());
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        h.get_by_label("Close mixer");
        let close = h.get_by_label("Close mixer");
        close.focus();
        h.run_steps(1);
        assert!(h.get_by_label("Close mixer").is_focused());
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        h.get_by_label("Pop out");
        assert!(h.query_by_label("Close mixer").is_none());
    });
}

#[test]
fn view_menu_shortcut_and_help_expose_the_toggle() {
    docked(|h| {
        h.get_by_label("View").click();
        h.run_steps(3);
        h.get_by_label("Mixer in separate window Ctrl+Shift+M")
            .click();
        h.run_steps(4);
        h.get_by_label("Close mixer");
        // The same toggle shortcut returns the mixer to the dock.
        h.key_press_modifiers(
            egui::Modifiers {
                command: true,
                shift: true,
                ..Default::default()
            },
            egui::Key::M,
        );
        h.run_steps(4);
        h.get_by_label("Pop out");
        assert!(h.query_by_label("Close mixer").is_none());
        // Ctrl+Shift+M detaches again, without a Key::M conflict.
        h.key_press_modifiers(
            egui::Modifiers {
                command: true,
                shift: true,
                ..Default::default()
            },
            egui::Key::M,
        );
        h.run_steps(4);
        h.get_by_label("Close mixer");

        // Return focus to the parent before opening shortcut help. In the
        // embedded fallback an open child can cover the parent's menu bar.
        h.get_by_label("Close mixer").click();
        h.run_steps(6);
        h.get_by_label("Keyboard shortcuts").click();
        h.run_steps(4);
        h.get_by_label("Mixer in separate window");
        h.get_by_label("Ctrl+Shift+M");
        h.get_by_label("Close shortcuts").click();
        h.run_steps(3);
    });
}

#[test]
fn typing_space_does_not_drive_transport() {
    embedded(|h| {
        let search = h.get_by_label("Search browser");
        search.focus();
        h.run_steps(2);
        assert!(h.get_by_label("Search browser").is_focused());
        assert!(!h.state().as_ref().unwrap().session.engine().playing);
        h.key_press(egui::Key::Space);
        h.run_steps(4);
        assert!(!h.state().as_ref().unwrap().session.engine().playing);
    });
}

#[test]
fn toggle_mid_fader_drag_separates_the_next_undo_step() {
    use rizz_ui::model::ModelAction;
    docked(|h| {
        let depth = h.state().as_ref().unwrap().session.undo_len();
        let initial = h.state().as_ref().unwrap().session.doc().master_volume_db;
        let start = h.get_by_label("Master volume").rect().center();
        let end = start + vec2(0., 24.);
        h.hover_at(start);
        h.step();
        h.drag_at(start);
        h.step();
        h.hover_at(end);
        h.step();
        let dragged = h
            .state()
            .as_ref()
            .unwrap()
            .session
            .document()
            .master()
            .volume_db()
            .get();
        assert_ne!(dragged, initial);
        assert_eq!(h.state().as_ref().unwrap().session.undo_len(), depth);
        h.key_press_modifiers(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::M,
        );
        h.step();
        h.drop_at(end);
        h.run_steps(3);
        let app = h.state_mut().as_mut().unwrap();
        assert!(app.shell.mixer_window_detached());
        let session = &mut app.session;
        assert_eq!(session.undo_len(), depth + 1);
        session.apply(ModelAction::SetMasterVolume(1.)).unwrap();
        assert_eq!(session.undo_len(), depth + 2);
        session.apply(ModelAction::Undo).unwrap();
        assert_eq!(session.document().master().volume_db().get(), dragged);
        session.apply(ModelAction::Undo).unwrap();
        assert_eq!(session.document().master().volume_db().get(), initial);
    });
}

#[test]
fn undo_works_from_docked_and_detached_windows() {
    docked(|h| {
        let app = h.state_mut().as_mut().unwrap();
        let original = app.session.doc().master_volume_db;
        let depth = app.session.undo_len();
        app.session
            .apply(rizz_ui::model::ModelAction::SetMasterVolume(-4.5))
            .unwrap();
        h.run_steps(3);
        assert_eq!(h.state().as_ref().unwrap().session.undo_len(), depth + 1);
        // Undo from the docked window.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(4);
        let app = h.state().as_ref().unwrap();
        assert_eq!(app.session.undo_len(), depth);
        assert_eq!(app.session.doc().master_volume_db, original);
        // Redo, detach, then undo from the detached child window.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
        h.run_steps(4);
        let app = h.state().as_ref().unwrap();
        assert_eq!(app.session.undo_len(), depth + 1);
        assert_eq!(app.session.doc().master_volume_db, -4.5);
        h.get_by_label("Pop out").click();
        h.run_steps(4);
        h.get_by_label("Master output").click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(4);
        let app = h.state().as_ref().unwrap();
        assert_eq!(app.session.undo_len(), depth);
        assert_eq!(app.session.doc().master_volume_db, original);
    });
}

#[test]
fn launch_preference_round_trip() {
    let profile = Profile::new();
    {
        let mut h = Harness::builder()
            .with_size(vec2(1440., 900.))
            .build_ui_state(
                |ui, app: &mut Option<RizzApp>| {
                    ui.ctx().set_embed_viewports(true);
                    app.get_or_insert_with(|| RizzApp::null_audio(ui.ctx(), &profile.0).unwrap())
                        .ui(ui);
                },
                None,
            );
        h.run_steps(4);
        use egui::accesskit::Toggled;
        let option = h.get_by_label("Open mixer detached on launch");
        assert_eq!(option.accesskit_node().toggled(), Some(Toggled::False));
        option.click();
        h.run_steps(5);
        assert_eq!(
            h.get_by_label("Open mixer detached on launch")
                .accesskit_node()
                .toggled(),
            Some(Toggled::True)
        );
    }
    let mut h = Harness::builder()
        .with_size(vec2(1440., 900.))
        .build_ui_state(
            |ui, app: &mut Option<RizzApp>| {
                ui.ctx().set_embed_viewports(true);
                app.get_or_insert_with(|| RizzApp::null_audio(ui.ctx(), &profile.0).unwrap())
                    .ui(ui);
            },
            None,
        );
    h.run_steps(6);
    h.get_by_label("Close mixer");
    h.get_by_label("Mixer is open in its own window");
    h.get_by_label("Close mixer").click();
    h.run_steps(5);
    assert_eq!(
        h.get_by_label("Open mixer detached on launch")
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

fn probe_builder() -> egui::ViewportBuilder {
    Mixer.window_builder("W0", Some(Mixer.default_inner()))
}

struct Probe {
    app: RizzApp,
    layout: LayoutState,
    dock: docks::DockState,
}

#[test]
fn spike_embeds_and_returns_the_dock_on_close() {
    let profile = Profile::new();
    let mut h = Harness::builder()
        .with_size(vec2(1600., 900.))
        .build_ui_state(
            |ui, state: &mut (Option<Probe>, bool)| {
                ui.ctx().set_embed_viewports(true);
                let p = state.0.get_or_insert_with(|| Probe {
                    app: RizzApp::null_audio(ui.ctx(), &profile.0).unwrap(),
                    layout: LayoutState::default(),
                    dock: Default::default(),
                });
                if state.1 {
                    state.1 = Mixer.show(ui.ctx(), probe_builder(), |ui, class, _| {
                        assert!(class == egui::ViewportClass::EmbeddedWindow);
                        let close = ui.button("Close mixer").clicked();
                        p.mixer(ui);
                        !close
                    });
                } else {
                    p.mixer(ui);
                }
            },
            (None, true),
        );
    h.run_steps(4);
    h.get_by_label("Master output");
    h.get_by_label("Close mixer").click();
    h.run_steps(6);
    assert!(!h.state().1);
    h.get_by_label("Master output");
}

impl Probe {
    fn mixer(&mut self, ui: &mut Ui) {
        let mut intents = Intents::default();
        docks::bottom_dock(
            ui,
            &mut self.layout,
            &mut self.dock,
            &self.app.session,
            &mut intents,
        );
        for action in intents.actions {
            self.app.session.apply(action).unwrap();
        }
        for cmd in intents.commands {
            self.app.command(cmd);
        }
    }
}

thread_local! {
    // The deferred callback cannot capture a !Send session. Like eframe, this
    // integration invokes both viewports on the event-loop thread.
    static PROBE: RefCell<Option<Probe>> = const { RefCell::new(None) };
    static CHILD: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

fn input(viewport_id: ViewportId, height: f32) -> RawInput {
    let mut input = RawInput {
        viewport_id,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            vec2(1440., height),
        )),
        ..Default::default()
    };
    if viewport_id != ViewportId::ROOT {
        input.viewports.entry(viewport_id).or_default().parent = Some(ViewportId::ROOT);
    }
    input
}

fn child(ctx: &Context, draw: impl FnMut(&mut Ui)) {
    let start = Instant::now();
    let mut out = ctx.run_ui(input(Mixer.id(), 360.), draw);
    out.textures_delta.clear();
    std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
    CHILD.set(CHILD.get() + start.elapsed());
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Docked,
    Immediate,
    Deferred,
}

fn frame(ctx: &Context, mode: Mode) {
    let height = if mode == Mode::Docked { 1080. } else { 720. };
    let mut out = ctx.run_ui(input(ViewportId::ROOT, height), |ui| {
        PROBE.with_borrow_mut(|p| {
            let probe = p.as_mut().unwrap();
            if mode == Mode::Docked {
                egui::Panel::bottom("probe")
                    .exact_size(360.)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| probe.mixer(ui));
            }
            probe.app.ui(ui);
            match mode {
                Mode::Docked => (),
                Mode::Immediate => Mixer.show(ctx, probe_builder(), |ui, _, _| probe.mixer(ui)),
                Mode::Deferred => {
                    ctx.show_viewport_deferred(Mixer.id(), probe_builder(), |ui, _| {
                        PROBE.with_borrow_mut(|p| p.as_mut().unwrap().mixer(ui));
                    })
                }
            }
        });
    });
    out.textures_delta.clear();
    std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
    if mode == Mode::Deferred {
        let cb = out.viewport_output[&Mixer.id()]
            .viewport_ui_cb
            .as_ref()
            .unwrap();
        child(ctx, |ui| cb(ui));
    }
}

fn cpu_ns() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn missing_monitor_close_redocks_and_returns_focus_with_shared_history() {
    use egui::{Key, Modifiers, ViewportCommand, pos2};
    use rizz_ui::app_shell::detached::{Display, PanelPlacement};
    use rizz_ui::app_shell::layout::DockTab;
    use rizz_ui::model::ModelAction;

    let profile = Profile::new();
    let local = rizzdaw::AppPaths::under(&profile.0).local;
    std::fs::create_dir_all(&local).unwrap();
    let path = local.join("detached-windows.json");
    let mut prefs = DetachedPreferences {
        open_mixer_detached_on_launch: true,
        ..Default::default()
    };
    prefs.set_placement(
        Mixer,
        PanelPlacement {
            monitor_name: Some("Unplugged".into()),
            monitor_bounds: Some([1920., 0., 1920., 1080.]),
            origin: Some([80., 40.]),
            inner_size: [1200., 400.],
            ..Default::default()
        },
    );
    std::fs::write(&path, serde_json::to_vec(&prefs).unwrap()).unwrap();

    let ctx = Context::default();
    ctx.set_embed_viewports(false);
    let mut app = RizzApp::null_audio(&ctx, &profile.0).unwrap();
    assert!(app.shell.mixer_window_detached());
    app.shell.set_detached_displays(
        vec![Display {
            name: Some("Main".into()),
            bounds: [0., 0., 1920., 1080.],
            work: [0., 0., 1920., 1040.],
            scale: 1.,
        }],
        Some(0),
        true,
    );
    let original = app.session.doc().master_volume_db;
    let depth = app.session.undo_len();
    app.session
        .apply(ModelAction::SetMasterVolume(-4.5))
        .unwrap();

    thread_local! {
        static POSITION: Cell<egui::Pos2> = const { Cell::new(egui::Pos2::ZERO) };
        static CLOSE: Cell<bool> = const { Cell::new(false) };
    }
    Context::set_immediate_viewport_renderer(|ctx, viewport| {
        assert_eq!(viewport.ids.this, Mixer.id());
        let mut raw = input(Mixer.id(), 400.);
        let size = vec2(1200., 400.);
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let info = raw.viewports.get_mut(&Mixer.id()).unwrap();
        info.focused = Some(true);
        info.native_pixels_per_point = Some(1.);
        info.outer_rect = Some(egui::Rect::from_min_size(POSITION.get(), size));
        info.inner_rect = info.outer_rect;
        if CLOSE.get() {
            info.events.push(egui::ViewportEvent::Close);
        }
        let out = ctx.run_ui(raw, viewport.viewport_ui_cb);
        for cmd in &out.viewport_output[&Mixer.id()].commands {
            if let ViewportCommand::OuterPosition(pos) = cmd {
                POSITION.set(*pos);
            }
        }
    });
    let root = |app: &mut RizzApp| {
        let mut raw = input(ViewportId::ROOT, 900.);
        raw.focused = false;
        raw.viewports.entry(ViewportId::ROOT).or_default().focused = Some(false);
        ctx.run_ui(raw, |ui| app.ui(ui))
    };
    let _ = root(&mut app);
    assert_eq!(POSITION.get(), pos2(360., 320.));
    let _ = root(&mut app); // acknowledge the move before closing
    app.shell.layout.dock_tab = DockTab::Devices;
    app.shell.layout.dock_open = false;
    CLOSE.set(true);
    let out = root(&mut app);
    assert!(
        out.viewport_output[&ViewportId::ROOT]
            .commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Focus))
    );
    assert!(!app.shell.mixer_window_detached());
    assert!(app.shell.layout.dock_open);
    assert_eq!(app.shell.layout.dock_tab, DockTab::Mixer);
    let saved: DetachedPreferences = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert!(saved.open_mixer_detached_on_launch);
    assert_eq!(saved.placement(Mixer).monitor_name.as_deref(), Some("Main"));
    assert_eq!(saved.placement(Mixer).origin, Some([360., 320.]));
    assert_eq!(saved.placement(Mixer).inner_size, [1200., 400.]);

    // Acknowledge root focus and undo the pre-close edit from the dock.
    assert_eq!(app.session.undo_len(), depth + 1);
    let mut raw = input(ViewportId::ROOT, 900.);
    raw.focused = true;
    raw.viewports.entry(ViewportId::ROOT).or_default().focused = Some(true);
    raw.events.push(egui::Event::Key {
        key: Key::Z,
        physical_key: None,
        modifiers: Modifiers::COMMAND,
        pressed: true,
        repeat: false,
    });
    let _ = ctx.run_ui(raw, |ui| app.ui(ui));
    assert_eq!(app.session.undo_len(), depth);
    assert_eq!(app.session.doc().master_volume_db, original);
}

#[test]
fn native_child_keyboard_scope_and_text_entry() {
    thread_local! {
        static KEYS: RefCell<Vec<(egui::Key, egui::Modifiers)>> = const { RefCell::new(Vec::new()) };
        static FRAMES: Cell<usize> = const { Cell::new(0) };
        static CLOSE: Cell<bool> = const { Cell::new(false) };
        static EDITING: Cell<bool> = const { Cell::new(false) };
    }
    let profile = Profile::new();
    let ctx = Context::default();
    ctx.set_embed_viewports(false);
    Context::set_immediate_viewport_renderer(|ctx, viewport| {
        assert_eq!(viewport.ids.this, Mixer.id());
        let mut raw = input(Mixer.id(), 360.);
        if CLOSE.replace(false) {
            raw.viewports
                .entry(Mixer.id())
                .or_default()
                .events
                .push(egui::ViewportEvent::Close);
        }
        raw.focused = true;
        raw.viewports.entry(Mixer.id()).or_default().focused = Some(true);
        KEYS.with(|keys| {
            for (key, modifiers) in keys.borrow_mut().drain(..) {
                raw.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    modifiers,
                    pressed: true,
                    repeat: false,
                });
                raw.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    modifiers,
                    pressed: false,
                    repeat: false,
                });
            }
        });
        let mut draw = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(raw, |ui| {
            assert_eq!(ctx.viewport_id(), Mixer.id());
            assert!(ui.input(|i| i.focused && i.viewport().focused == Some(true)));
            let field = ui.text_edit_singleline(&mut String::new());
            if EDITING.get() {
                field.request_focus();
                assert!(field.has_focus() && ctx.text_edit_focused());
            } else {
                field.surrender_focus();
            }
            draw(ui);
        });
        // These CPU-only contexts never submit textures to a GPU renderer.
        out.textures_delta.clear();
        std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
        FRAMES.with(|frames| frames.set(frames.get() + 1));
    });
    let mut app = RizzApp::null_audio(&ctx, &profile.0).unwrap();
    app.shell.set_detached_preferences(DetachedPreferences {
        open_mixer_detached_on_launch: true,
        ..Default::default()
    });
    let root_frame = |app: &mut RizzApp| {
        let mut raw = input(ViewportId::ROOT, 900.);
        raw.focused = false;
        raw.viewports.entry(ViewportId::ROOT).or_default().focused = Some(false);
        let mut out = ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
    };
    root_frame(&mut app);
    root_frame(&mut app);
    assert!(FRAMES.with(|frames| frames.get()) >= 2);
    assert!(app.shell.mixer_window_detached());

    // Space in the focused child (the root input has no key) plays.
    KEYS.with(|keys| {
        keys.borrow_mut()
            .push((egui::Key::Space, egui::Modifiers::NONE));
    });
    root_frame(&mut app);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !app.session.engine().playing {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(3));
        root_frame(&mut app);
    }

    // A focused text editor suppresses the child lookup.
    EDITING.set(true);
    root_frame(&mut app);
    KEYS.with(|keys| {
        keys.borrow_mut()
            .push((egui::Key::Space, egui::Modifiers::NONE));
    });
    root_frame(&mut app);
    let after_key = app.session.engine().position_samples;
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.session.engine().position_samples < after_key + 2048 {
        assert!(app.session.engine().playing && Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(3));
        root_frame(&mut app);
    }
    assert!(app.session.engine().playing);
    EDITING.set(false);

    // Undo from the child uses the same native undo stack.
    let original = app.session.doc().master_volume_db;
    let depth = app.session.undo_len();
    app.session
        .apply(rizz_ui::model::ModelAction::SetMasterVolume(-4.5))
        .unwrap();
    KEYS.with(|keys| {
        keys.borrow_mut()
            .push((egui::Key::Z, egui::Modifiers::COMMAND));
    });
    root_frame(&mut app);
    assert_eq!(app.session.undo_len(), depth);
    assert_eq!(app.session.doc().master_volume_db, original);

    // A native close and toggle on the same pass must not reopen the child.
    CLOSE.set(true);
    KEYS.with(|keys| {
        keys.borrow_mut().push((
            egui::Key::M,
            egui::Modifiers {
                command: true,
                shift: true,
                ..Default::default()
            },
        ));
    });
    root_frame(&mut app);
    assert!(!app.shell.mixer_window_detached());
    let frames = FRAMES.with(|frames| frames.get());
    root_frame(&mut app);
    assert_eq!(FRAMES.with(|frames| frames.get()), frames);
}

#[test]
#[ignore = "Linux release measurement; set RIZZ_W0=1"]
fn playback() {
    assert_eq!(std::env::var("RIZZ_W0").as_deref(), Ok("1"));
    let profile = Profile::new();
    let ctx = Context::default();
    ctx.set_embed_viewports(false);
    Context::set_immediate_viewport_renderer(|ctx, vp| {
        assert_eq!(vp.ids.this, Mixer.id());
        child(ctx, vp.viewport_ui_cb);
    });
    let mut app = profile.playback(&ctx);
    app.shell.layout.dock_open = false;
    PROBE.set(Some(Probe {
        app,
        layout: LayoutState::default(),
        dock: Default::default(),
    }));
    const FRAMES: usize = 180;
    for mode in [Mode::Docked, Mode::Immediate, Mode::Deferred] {
        for _ in 0..30 {
            frame(&ctx, mode);
            std::thread::sleep(Duration::from_millis(16));
        }
        CHILD.set(Duration::ZERO);
        let mut changes = [0; 32];
        let mut last = [0.; 32];
        let mut total = Duration::ZERO;
        let cpu = cpu_ns();
        for _ in 0..FRAMES {
            let start = Instant::now();
            frame(&ctx, mode);
            total += start.elapsed();
            PROBE.with_borrow(|p| {
                let s = &p.as_ref().unwrap().app.session;
                assert!(s.engine().playing);
                for i in 0..32 {
                    let peak = s.track_meter(i).peak_l;
                    if peak > 0. && peak != last[i] {
                        changes[i] += 1;
                    }
                    last[i] = peak;
                }
            });
            std::thread::sleep(Duration::from_secs_f64(1. / 60.).saturating_sub(start.elapsed()));
        }
        let cpu = (cpu_ns() - cpu) as f64 / FRAMES as f64 / 1e6;
        let ms = |d: Duration| d.as_secs_f64() * 1000. / FRAMES as f64;
        let min = changes.into_iter().min().unwrap();
        println!(
            "{mode:?}: root {:.3} child {:.3} cpu {cpu:.3} ms min changes {min}",
            ms(total - CHILD.get()),
            ms(CHILD.get())
        );
        assert!(min > 30);
    }
    PROBE.set(None);
}
