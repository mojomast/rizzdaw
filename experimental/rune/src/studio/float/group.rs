//! A Mixer host may borrow Devices from the dock. Keep the legacy Devices
//! flag for *independent* windows only: a restart must not spawn a phantom
//! second window, and releasing this child must never close its sibling.
use super::{Cx, El, Palette, Panel, SharedWindowSpec, Studio, Tx, fx, mix};
use rune::{Phase, ScrollSpec, el, row};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "grip.rs"]
pub(super) mod grip;
#[path = "split.rs"]
mod split;
use split::{Geometry, Split};

pub(super) const MIXER_MIN: (f32, f32) = (720., 300.);

/// `None` in layout.json predates automatic group recall. An explicit
/// Separate records a redock so an older Compose save cannot undo it.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub(crate) struct SavedGroup(GroupLayout);

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum GroupLayout {
    Separate,
    Joined {
        ratio_bp: u16,
        vertical: bool,
        swapped: bool,
    },
}

impl From<serde_json::Value> for SavedGroup {
    fn from(value: serde_json::Value) -> Self {
        // An invalid optional split must not discard recents or audio prefs.
        match serde_json::from_value(value) {
            Ok(
                group @ GroupLayout::Joined {
                    ratio_bp: 1..=9999, ..
                },
            ) => Self(group),
            _ => Self(GroupLayout::Separate),
        }
    }
}

/// Mirror commits synchronously for both the debounced save and immediate
/// quit. The model excludes uncommitted drags and viewport clamping.
fn remember(s: &mut Studio) {
    let saved = SavedGroup(
        match (
            s.float_group.saved_ratio(),
            s.float_group.saved_arrangement(),
        ) {
            (Some(ratio_bp), Some((vertical, swapped))) => GroupLayout::Joined {
                ratio_bp,
                vertical,
                swapped,
            },
            _ => GroupLayout::Separate,
        },
    );
    if s.layout.float_mixer_devices != Some(saved) {
        s.layout.float_mixer_devices = Some(saved);
        s.layout.mark();
    }
}

#[derive(Default)]
pub(crate) struct GroupState {
    pub(super) grip: grip::State,
    split: Option<Split>,
    revision: u64,
    pending_ratio: Option<u16>,
    pending_arrangement: (bool, bool),
    // WindowHandle::close is queued. A project open in the same turn must
    // honour the redock instead of recreating that host.
    closing: std::collections::HashSet<&'static str>,
    // The first Editor and Browser hosts retain their historical native
    // keys. Never reuse those keys after close or project replacement.
    issued: std::collections::HashSet<&'static str>,
}

impl GroupState {
    pub(crate) fn saved_ratio(&self) -> Option<u16> {
        self.split.as_ref()?.committed_ratio()
    }

    /// (stacked vertically, Devices first). The ratio always sizes the first slot.
    pub(crate) fn saved_arrangement(&self) -> Option<(bool, bool)> {
        self.split.as_ref()?.arrangement()
    }

    pub(crate) fn request_arrangement(&mut self, vertical: bool, swapped: bool) {
        self.pending_arrangement = (vertical, swapped);
    }

    /// Startup intent only. It does not detach Devices or open a window.
    pub(crate) fn request_restore(&mut self, ratio: u16) {
        self.pending_ratio = (1..10_000).contains(&ratio).then_some(ratio);
    }

    pub(super) fn joined(&self) -> bool {
        self.split.is_some()
    }

    pub(super) fn request_close(&mut self, panel: Panel) {
        self.grip.close(panel);
        self.closing.insert(panel.key());
    }
}

/// After a successful Studio replacement, carry only the committed layout
/// across the session boundary. A Rune host retains pointer captures, text
/// focus and input closures (including old DeviceIds and drag baselines).
/// Reopening even the same project must start with a fresh input tree.
pub(crate) fn project_replaced(s: &mut Studio, tx: &mut Tx) {
    crate::workspace::project_replaced(s, tx);
    s.float_group.grip = grip::State::default();
    if let Some(split) = &mut s.float_group.split {
        split.cancel();
    }
    s.float_group.revision += 1;
    for panel in Panel::all() {
        let Some(old) = s.float_handles.get(panel.key()) else {
            continue;
        };
        if old.is_closed() || s.float_group.closing.contains(panel.key()) {
            retire(s, panel);
            continue;
        }
        // The old key becomes stale in this same turn, before Rune drains
        // either request. Its late close cannot cancel the new host's edit.
        old.close();
        super::open_host(s, panel, tx, true);
    }
}

/// Consume before suppression and reconciliation: an existing or failed
/// host must never make a startup request eligible on a subsequent poll.
pub(super) fn take_restore(s: &mut Studio) -> Option<(u16, bool, bool)> {
    let (vertical, swapped) = std::mem::take(&mut s.float_group.pending_arrangement);
    let legacy = s.float_group.pending_ratio.take();
    if s.layout.floats_restored
        || Panel::Devices.floated(s)
        || s.float_handles.contains_key(Panel::Mixer.key())
        || s.float_handles.contains_key(Panel::Devices.key())
    {
        return None;
    }
    match s.layout.float_mixer_devices {
        Some(SavedGroup(GroupLayout::Joined {
            ratio_bp,
            vertical,
            swapped,
        })) => {
            // A committed group owns its host even if legacy window flags
            // were cleared on teardown. A deliberate redock writes Separate.
            s.layout.float_mixer = true;
            Some((ratio_bp, vertical, swapped))
        }
        None if s.layout.float_mixer => Some((legacy?, vertical, swapped)),
        _ => None,
    }
}

pub(super) fn restore(s: &mut Studio, (ratio, vertical, swapped): (u16, bool, bool)) {
    if s.float_handles
        .get(Panel::Mixer.key())
        .is_some_and(|handle| !handle.is_closed())
    {
        join(s, Split::new(ratio, vertical, swapped));
    }
}

pub(super) fn owner(s: &Studio, panel: Panel) -> Panel {
    if panel == Panel::Devices && s.float_group.joined() {
        Panel::Mixer
    } else {
        panel
    }
}

// SharedWindowSpec takes function pointers. Put the attempt identity in
// Rune's native key and keep the existing stable panel slots in Studio.
pub(super) fn open_key(s: &mut Studio, panel: Panel) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    match panel {
        Panel::Mixer => mix::cancel_gestures(s), // wheel deadlines use the owning Tx clock
        Panel::Devices => release_devices(s),
        Panel::Editor | Panel::Browser if s.float_group.issued.insert(panel.key()) => {
            return panel.key().into();
        }
        Panel::Editor | Panel::Browser => {}
    }
    format!("{}:{}", panel.key(), NEXT.fetch_add(1, Ordering::Relaxed))
}

pub(super) fn base_key(key: &str) -> &str {
    match key.split_once(':') {
        Some((base, id)) if id.parse::<u64>().is_ok() => base,
        _ => key,
    }
}

pub(super) fn current(s: &Studio, key: Option<&str>) -> bool {
    Panel::from_window_key(key).is_some_and(|panel| owns(s, panel, key))
}

pub(super) fn owns(s: &Studio, panel: Panel, key: Option<&str>) -> bool {
    s.float_handles
        .get(panel.key())
        .is_some_and(|handle| Some(handle.key()) == key)
}

pub(super) fn configure(
    mut spec: SharedWindowSpec<Studio>,
    panel: Panel,
) -> SharedWindowSpec<Studio> {
    if panel == Panel::Mixer {
        spec = spec.min_size(MIXER_MIN);
    }
    spec.on_key(|s, event, tx| current(s, tx.window_key()) && super::shared_key(s, event, tx))
        .on_key_capture(|s, event, tx| {
            if !current(s, tx.window_key()) || s.project_path.active() {
                return true;
            }
            if event.key == rune::Key::Escape
                && owns(s, Panel::Devices, tx.window_key())
                && s.float_group.grip.cancel()
            {
                tx.cancel_pointer();
                tx.instant();
                return true;
            }
            if event.key == rune::Key::Escape
                && Panel::from_window_key(tx.window_key()) == Some(Panel::Mixer)
                && let Some(split) = &mut s.float_group.split
                && split.previewing()
            {
                split.cancel();
                tx.instant();
                return true;
            }
            crate::studio_key_capture(s, event, tx)
        })
        .on_key_up_capture(|s, event, tx| {
            !current(s, tx.window_key()) || super::shared_key_up(s, event, tx)
        })
        .on_visibility(|s, visible, tx| {
            if current(s, tx.window_key())
                && let Some(panel) = Panel::from_window_key(tx.window_key())
            {
                s.float_group.grip.visible(panel, visible);
                // The display or its scale may have changed while occluded.
                // Rune deduplicates reports, so sample once on reappearance.
                if visible
                    && let Some(handle) = s.float_handles.get(panel.key())
                    && let Some(placement) = handle.placement()
                {
                    super::record_placement(s, placement, tx);
                }
                // Occlusion/minimization need not deliver a focus change. A
                // later release must not commit the hidden divider's preview.
                if !visible
                    && panel == Panel::Mixer
                    && let Some(split) = &mut s.float_group.split
                    && split.previewing()
                {
                    split.cancel();
                    tx.cancel_pointer();
                    tx.instant();
                }
            }
        })
        .on_focus(|s, focused, tx| {
            if current(s, tx.window_key()) {
                if !focused && owns(s, Panel::Devices, tx.window_key()) {
                    crate::fx::exact::blur(s, tx);
                    s.float_group.grip.cancel();
                }
                if !focused
                    && Panel::from_window_key(tx.window_key()) == Some(Panel::Mixer)
                    && let Some(split) = &mut s.float_group.split
                {
                    split.cancel();
                }
                crate::typing::focus(s, focused);
            }
        })
}

fn release_devices(s: &mut Studio) {
    // fx::view delegates to Forge only when Compose doesn't own it.
    if !crate::workspace::mounted(s, crate::workspace::Panel::Forge) && crate::forge::editing(s) {
        crate::typing::cancel(s);
    }
}

pub(super) fn redock_devices(s: &mut Studio) {
    if s.float_group.split.take().is_some() {
        release_devices(s);
        s.float_group.revision += 1;
        remember(s);
    }
}

fn retire(s: &mut Studio, panel: Panel) {
    s.float_group.grip.close(panel);
    s.float_handles.remove(panel.key());
    s.float_group.closing.remove(panel.key());
    match panel {
        Panel::Mixer => {
            mix::cancel_gestures(s);
            redock_devices(s);
        }
        Panel::Devices => release_devices(s),
        Panel::Editor => {
            super::cancel_inspector(s, true);
        }
        Panel::Browser => {}
    }
    panel.set_floated(s, false);
    if matches!(panel, Panel::Mixer | Panel::Devices) {
        remember(s);
    }
    s.layout.mark();
}

pub(super) fn close(s: &mut Studio, tx: &mut Tx) {
    // Rune also sends on_close to every shared window during app quit.
    // That is teardown, not a request to forget the saved group.
    if !rune::quitting() {
        close_key(s, tx.window_key());
    }
}

fn close_key(s: &mut Studio, key: Option<&str>) {
    if current(s, key)
        && let Some(panel) = Panel::from_window_key(key)
    {
        retire(s, panel);
    }
}

// A rejected request may never install a host or run on_close. Run this
// from the existing primary poll before deciding who owns Mixer/Browser polling.
pub(super) fn reconcile(s: &mut Studio) {
    for panel in Panel::all() {
        if s.float_handles
            .get(panel.key())
            .is_some_and(rune::WindowHandle::is_closed)
            && !rune::quitting()
        {
            retire(s, panel);
        }
    }
}

/// Recover an unreachable host from the primary window. Bind the press to
/// the displayed owner and scope: a replacement or newly joined sibling
/// must not be closed by a retained button from the previous frame.
pub(crate) fn recovery(s: &Studio, p: &Palette, panel: Panel, key: &'static str) -> El {
    let host = owner(s, panel);
    let joined = host == Panel::Mixer && s.float_group.joined();
    let label = match panel {
        Panel::Mixer if joined => "Dock Mixer + Devices",
        Panel::Mixer => "Dock Mixer",
        Panel::Devices => "Dock Devices",
        Panel::Editor => "Dock Editor",
        Panel::Browser => "Dock Browser",
    };
    let generation = s.float_handles.get(host.key()).map(|h| h.key().to_owned());
    p.control(key, label, 188., false, |_| {})
        .disabled(generation.is_none())
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if panel.floated(s)
                && owner(s, panel) == host
                && owns(s, host, generation.as_deref())
                && (host != Panel::Mixer || s.float_group.joined() == joined)
                && !s.project_path.active()
            {
                super::toggle_float(s, panel, tx);
            }
        })
}

/// Prevent the full-page shortcut from bypassing bottom::view's single-owner guard.
pub(crate) fn detached_page(s: &Studio, p: &Palette, w: f32, h: f32) -> Option<El> {
    let (panel, label) = match s.page {
        crate::Page::Mixer => (Panel::Mixer, "Focus floating Mixer"),
        crate::Page::Devices => (Panel::Devices, "Focus floating Devices"),
        crate::Page::Browser => (Panel::Browser, "Focus floating Browser"),
        _ => return None,
    };
    panel.floated(s).then(|| {
        rune::col()
            .size(w, h)
            .center()
            .gap(8.)
            .child(
                p.control("float-focus", label, 188., false, |_| {})
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if panel.floated(s) {
                            super::float(s, panel, tx);
                        }
                    }),
            )
            .child(recovery(s, p, panel, "page-redock"))
    })
}

fn valid(s: &Studio, tx: &Tx, revision: u64) -> bool {
    s.layout.float_mixer
        && current(s, tx.window_key())
        && Panel::from_window_key(tx.window_key()) == Some(Panel::Mixer)
        && s.float_group.revision == revision
}

fn add_devices(s: &mut Studio, tx: &mut Tx, vertical: bool) {
    if Panel::Devices.floated(s) {
        super::float(s, Panel::Devices, tx);
        return;
    }
    join(s, Split::new(5000, vertical, false));
    tx.focus_when_shown("float-divider", true);
}

fn join(s: &mut Studio, split: Split) {
    release_devices(s);
    s.float_group.split = Some(split);
    s.float_group.revision += 1;
    remember(s);
}

pub(super) fn view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    if !current(s, cx.window_key()) || !s.layout.float_mixer {
        return el();
    }
    super::configure_help(s, cx);
    let (host_w, host_h) = cx.window_size();
    let joined = s.float_group.joined();
    // Work-area recovery may lower the native minimum below the space
    // required by two panes. Keep the joined layout and its controls on a
    // scrollable canvas rather than replacing both editors with an error.
    let (w, h) = if joined {
        (host_w.max(MIXER_MIN.0), host_h.max(MIXER_MIN.1))
    } else {
        (host_w, host_h)
    };
    let p = Palette::new(s.style, w, h, cx.env().scale);
    let strip = 36. * p.scale;
    let height = (h - strip).max(1.);
    let revision = s.float_group.revision;
    let hovering = s.float_group.grip.hovering;
    let mut bar = row()
        .key("float-strip")
        .size(w, strip)
        .px(8.)
        .gap(6.)
        .center()
        .fill(if hovering { p.accent } else { p.panel });
    if !joined || w >= 850. * p.scale {
        bar = bar.child(p.label(
            if hovering {
                "Release to add Devices beside Mixer"
            } else if joined {
                "Mixer + Devices"
            } else {
                "Mixer"
            },
            12.,
            650.,
            if hovering { p.bg } else { p.ink },
        ));
    }
    bar = bar.child(rune::spacer());
    let body = if let Some(split) = &s.float_group.split {
        bar = bar.child(
            p.control(
                "float-redock-devices",
                "Redock Devices",
                120.,
                false,
                |_| {},
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if valid(s, tx, revision) {
                    redock_devices(s);
                    tx.focus_when_shown("float-add-devices", true);
                }
            }),
        );
        if let Some(g) = split.solve(w, height) {
            bar = split_controls(bar, &p, g, revision);
            split_view(s, &p, g, revision)
        } else {
            el().size(w, height).center().child(p.label(
                "Enlarge this window or redock Devices",
                12.,
                550.,
                p.dim,
            ))
        }
    } else {
        let label = if s.layout.float_devices {
            "Focus floating Devices"
        } else {
            "Add Devices beside"
        };
        bar = bar.child(
            p.control("float-add-devices", label, 184., false, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if valid(s, tx, revision) {
                        add_devices(s, tx, false);
                    }
                }),
        );
        if !s.layout.float_devices {
            bar = bar.child(
                p.control("float-add-below", "Add Devices below", 166., false, |_| {})
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if valid(s, tx, revision) {
                            add_devices(s, tx, true);
                        }
                    }),
            );
        }
        mix::view(s, w, height)
    };
    bar = bar.child(
        p.control(
            "float-dock",
            if joined { "Dock both" } else { "Dock" },
            86.,
            false,
            |_| {},
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if valid(s, tx, revision) {
                tx.close_window();
            }
        }),
    );
    let canvas = el()
        .size(w, h)
        .fill(p.bg)
        .hover_motion_within(crate::art::hover_enter(), crate::art::hover_exit())
        .child(body.absolute(0., strip))
        .child(bar.absolute(0., 0.));
    let canvas = if w > host_w {
        row()
            .size(host_w, h)
            .min_h(h)
            .scroll_x()
            .child(canvas.min_w(w))
    } else {
        canvas
    };
    let root = if h > host_h {
        rune::col()
            .size(host_w, host_h)
            .scroll(ScrollSpec::default())
            .child(canvas.min_h(h))
    } else {
        canvas
    };
    // Transfers need the actual client size, not the larger scroll content.
    let root = grip::observe(root.key("float-mixer-window"), Panel::Mixer);
    super::path_guard(s, root, host_w, host_h)
}

fn split_controls(mut bar: El, p: &Palette, g: Geometry, revision: u64) -> El {
    let axis_label = if g.vertical { "Side by side" } else { "Stack" };
    for (key, label, width, vertical, swapped) in [
        ("float-axis", axis_label, 98., !g.vertical, g.swapped),
        ("float-swap", "Swap", 56., g.vertical, !g.swapped),
    ] {
        bar = bar.child(p.control(key, label, width, false, |_| {}).on_press(
            move |s: &mut Studio, tx: &mut Tx| {
                if valid(s, tx, revision)
                    && let Some(split) = &mut s.float_group.split
                    && split.arrange(vertical, swapped)
                {
                    // Invalidate callbacks retained by the previous orientation.
                    s.float_group.revision += 1;
                    remember(s);
                    tx.focus_when_shown(key, true);
                    tx.instant();
                }
            },
        ));
    }
    let (less, more) = if g.vertical {
        ("Shorten top", "Grow top")
    } else {
        ("Narrow left", "Widen left")
    };
    for (key, label, width, ratio) in [
        ("float-less", less, 94., g.bounded(g.ratio() - 0.05)),
        ("float-more", more, 94., g.bounded(g.ratio() + 0.05)),
        ("float-balance", "Balance", 76., 0.5),
    ] {
        bar = bar.child(p.control(key, label, width, false, |_| {}).on_press(
            move |s: &mut Studio, tx: &mut Tx| {
                resize(s, tx, revision, ratio);
            },
        ));
    }
    bar
}

fn resize(s: &mut Studio, tx: &mut Tx, revision: u64, ratio: f32) {
    if valid(s, tx, revision)
        && let Some(split) = &mut s.float_group.split
    {
        split.resize(ratio, true);
        remember(s);
        tx.instant();
    }
}

fn split_view(s: &Studio, p: &Palette, g: Geometry, revision: u64) -> El {
    let (w, h) = (g.width, g.height);
    let ratio = g.ratio();
    let panel = if g.swapped { "Devices" } else { "Mixer" };
    let (dimension, cursor, x, y, dw, dh, grip) = if g.vertical {
        (
            "top height",
            rune::Cursor::ResizeNs,
            0.,
            g.first,
            w,
            g.gap,
            (48., 2.),
        )
    } else {
        (
            "left width",
            rune::Cursor::ResizeEw,
            g.first,
            0.,
            g.gap,
            h,
            (2., 48.),
        )
    };
    let minimum = f64::from(g.min_ratio()) * 100.;
    let divider = el()
        .key("float-divider")
        .on_mount(move |s: &mut Studio, tx| {
            if valid(s, tx, revision) && s.float_group.grip.focus_revision.take() == Some(revision) {
                tx.focus("float-divider", true);
            }
        })
        .role("slider")
        .label(format!("{panel} {dimension} in percent"))
        .range_value((f64::from(ratio) * 100.).clamp(minimum, 100. - minimum), minimum, 100. - minimum)
        .help(format!("{panel} {dimension}: {:.0} pt. Drag or step with arrows. Double-click to balance; Escape cancels a drag.", g.first))
        .range_step(2.)
        .focusable(true)
        .focus_ring(2., -2., p.accent)
        .cursor(cursor)
        .size(dw, dh)
        .center()
        .fill(p.grid)
        .hover_fill(p.accent)
        .on_step(move |s: &mut Studio, delta, tx| {
            resize(s, tx, revision, g.bounded(ratio + delta as f32 * 0.02));
        })
        .on_step_limit(move |s: &mut Studio, end, tx| {
            resize(s, tx, revision, g.bounded(if end { 1. } else { 0. }));
        })
        .on_double_press(move |s: &mut Studio, tx: &mut Tx| {
            resize(s, tx, revision, 0.5);
        })
        .on_drag(move |s: &mut Studio, d, tx| {
            if !valid(s, tx, revision) {
                return;
            }
            let Some(split) = &mut s.float_group.split else {
                return;
            };
            if d.phase == Phase::Down {
                d.data = ratio;
            } else if !split.previewing() {
                // Focus loss or a keyboard transaction retired this capture.
                return;
            }
            let delta = if g.vertical { d.dy } else { d.dx };
            if d.cancelled() || (d.phase == Phase::Up && delta == 0.) {
                // A click to focus must not commit a minimum-clamped ratio.
                split.cancel();
            } else {
                split.resize(g.bounded(d.data + delta / g.extent()), d.phase == Phase::Up);
                if d.phase == Phase::Up {
                    remember(s);
                }
            }
            tx.instant();
        })
        .child(el().size(grip.0, grip.1).fill(p.dim).a11y_hidden());
    let [[mx, my, mw, mh], [fx_x, fx_y, fw, fh]] = g.panes();
    el().key("float-split")
        .size(w, h)
        .child(viewport(s, mix::view, mw, mh, 480.).absolute(mx, my))
        .child(
            viewport(s, fx::view, fw, fh, if fh < 620. { 980. } else { 760. }).absolute(fx_x, fx_y),
        )
        .child(divider.absolute(x, y))
}

// Keep the fixed rack columns usable below their design width, including
// the compact tier where the pedalboard consumes a whole extra column.
fn viewport(s: &Studio, render: fn(&Studio, f32, f32) -> El, w: f32, h: f32, min_w: f32) -> El {
    let (width, height) = (w.max(min_w), h.max(260.));
    let body = render(s, width, height).min_w(width).min_h(height);
    let body = row().size(w, height).min_h(height).scroll_x().child(body);
    if height > h {
        rune::col()
            .size(w, h)
            .scroll(ScrollSpec::default())
            .child(body)
    } else {
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::float::float;
    use rune::{Env, Key, KeyEvent, Runtime};

    fn fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json")
    }

    pub(super) fn studio() -> anyhow::Result<Runtime<Studio>> {
        let state = Studio::new(crate::Score::load(&fixture(), true)?);
        let size = (1280., 720.);
        let mut rt = rune::AppSpec::without_init("Studio", size, crate::view)
            .with_state(state)
            .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        Ok(rt)
    }

    pub(super) fn detach(rt: &mut Runtime<Studio>, panel: Panel) -> String {
        rt.update(|s, tx| float(s, panel, tx));
        rt.frame(0.016);
        rt.state.float_handles[panel.key()].key().to_owned()
    }

    // Reopen the very same song: stable track/device IDs alone would not
    // distinguish a retained input callback from one in the new session.
    fn reopen(rt: &mut Runtime<Studio>) {
        let previous = rt.state.session_id;
        rt.update(|s, tx| s.request(crate::Transition::Open(fixture()), tx));
        rt.frame(0.016);
        assert_ne!(rt.state.session_id, previous);
    }

    fn restore_poll(rt: &mut Runtime<Studio>) {
        rt.update(|s, tx| super::super::restore_floats_with(s, tx, || false));
        rt.frame(0.016);
    }

    #[test]
    fn disconnected_display_keeps_last_frame_until_recenter_is_reported() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let key = detach(&mut rt, Panel::Mixer);
        rt.with_window(&key, |w| {
            w.frame(0.);
            let report = |w: &mut Runtime<Studio>, p| {
                w.update(|s, tx| {
                    crate::float::record_placement(s, p, tx);
                });
                w.state.layout.placement_mixer.unwrap().position
            };
            let mut p = rune::WindowPlacement {
                position: (-1550, 40),
                work_area: Some(((-1600, 0), (1600, 1000))),
                content_size: (1200, 720),
                scale: 1.5,
                ..Default::default()
            };
            let original = p.position;
            assert_eq!(report(w, p), original);
            p.work_area = Some(((0, 0), (1920, 1080)));
            p.scale = 1.25;
            assert_eq!(report(w, p), original);
            p.position = (200, -800);
            assert_eq!(report(w, p), original);
            assert_eq!(w.state.layout.placement_mixer.unwrap().scale, 1.5);
            p.position = (360, 180);
            assert_eq!(report(w, p), p.position);
            assert_eq!(w.state.layout.placement_mixer.unwrap().scale, 1.25);
            p.position = (-80, 32);
            assert_eq!(report(w, p), p.position, "partially visible is legal");
            assert!(w.state.layout.placement_main.is_none());
        })
        .unwrap();
        Ok(())
    }

    #[test]
    fn project_reopen_mid_fit_keeps_last_confirmed_frame() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let mixer = detach(&mut rt, Panel::Mixer);
        let original = rune::WindowPlacement {
            position: (-1840, 32),
            work_area: Some(((-1920, 0), (1920, 1080))),
            content_size: (1500, 940),
            scale: 1.25,
            ..Default::default()
        };
        let mut next = rune::WindowPlacement {
            position: (0, 0),
            work_area: Some(((0, 0), (1440, 900))),
            scale: 1.5,
            ..original
        };
        rt.with_window(&mixer, |w| {
            w.frame(0.);
            w.update(|s, tx| {
                crate::float::record_placement(s, original, tx);
                crate::float::record_placement(s, next, tx);
                // Move landed but the native resize hasn't. Project open
                // retires this generation before its final placement event.
                next.position = (12, 18);
                crate::float::record_placement(s, next, tx);
                // Maximize interrupts the pending resize. Both the initial
                // report and a later update carry the unconfirmed bounds.
                for position in [(0, 0), (-8, -8)] {
                    let maximized = rune::WindowPlacement {
                        maximized: true,
                        position,
                        content_size: (1440, 900),
                        restore: Some((next.position, next.content_size)),
                        ..next
                    };
                    crate::float::record_placement(s, maximized, tx);
                    let saved = s.layout.placement_mixer.unwrap();
                    assert_eq!(saved.position, original.position);
                    assert_eq!(saved.restore, None);
                    assert!(!saved.maximized);
                }
            });
        })
        .unwrap();
        reopen(&mut rt);
        let new = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert_ne!(new, mixer);
        assert_eq!(
            rt.state.layout.placement_mixer.unwrap().position,
            original.position
        );
        rt.with_window(&new, |w| {
            w.frame(0.);
            w.update(|s, tx| {
                crate::float::record_placement(s, next, tx);
                assert_eq!(s.layout.placement_mixer.unwrap().scale, 1.25);
                next.content_size = (1416, 828);
                crate::float::record_placement(s, next, tx);
            });
        })
        .unwrap();
        let saved = rt.state.layout.placement_mixer.unwrap();
        assert_eq!(saved.position, (12, 18));
        assert_eq!(saved.content_size, (1416, 828));
        assert_eq!(saved.scale, 1.5);
        Ok(())
    }

    #[test]
    fn hidden_and_minimized_reports_keep_the_last_usable_placement() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let mixer = detach(&mut rt, Panel::Mixer);
        rt.with_window(&mixer, |w| {
            w.frame(0.);
            // Headless hosts have no desktop. Inject only the native samples;
            // the owning Tx and visibility transitions come from the host.
            let original = (-1280, 20);
            let mut sample = rune::WindowPlacement {
                position: original,
                content_size: (1200, 800),
                scale: 1.25,
                ..Default::default()
            };
            let report = |w: &mut Runtime<Studio>, sample| {
                w.update(|s, tx| {
                    crate::float::record_placement(s, sample, tx);
                });
            };
            report(w, sample);
            w.set_live_visible(false);
            sample.position = (40, 40);
            report(w, sample);
            assert_eq!(w.state.layout.placement_mixer.unwrap().position, original);
            w.set_live_visible(true);
            sample.minimized = true;
            report(w, sample);
            assert_eq!(w.state.layout.placement_mixer.unwrap().position, original);
            sample.minimized = false;
            report(w, sample);
            assert_eq!(w.state.layout.placement_mixer.unwrap().position, (40, 40));
            assert!(w.state.layout.placement_main.is_none());
        })
        .unwrap();
        Ok(())
    }

    #[test]
    fn hidden_restored_host_drops_divider_capture_without_redocking() -> anyhow::Result<()> {
        let mut rt = studio()?;
        rt.state.layout = serde_json::from_value(serde_json::json!({
            "float_mixer_devices": {"joined": {
                "ratio_bp": 6137, "vertical": true, "swapped": true
            }}
        }))?;
        restore_poll(&mut rt);
        let mixer = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        rt.with_window(&mixer, |w| {
            w.window_focus(true);
            w.frame(0.);
            let (x, y) = w.find("float-divider").unwrap();
            w.pointer_down(x, y);
            w.pointer_move(x, y - 48.);
            w.frame(0.016);
            assert!(w.state.float_group.split.as_ref().unwrap().previewing());
            // Exercise the shared host's visibility hook without a focus event.
            w.set_live_visible(false);
            assert!(!w.state.float_group.split.as_ref().unwrap().previewing());
            w.set_live_visible(true);
            w.pointer_up(x, y - 48.);
            w.frame(0.016);
            assert_eq!(w.state.float_group.saved_ratio(), Some(6137));
            assert_eq!(w.state.float_group.saved_arrangement(), Some((true, true)));
            assert!(w.find("fx-track").unwrap().1 < y && w.find("mix-bank").unwrap().1 > y);
        })
        .unwrap();
        restore_poll(&mut rt);
        assert_eq!(rt.shared_window_keys(), [mixer.as_str()]);
        assert!(!rt.state.layout.float_devices && Panel::Devices.floated(&rt.state));
        Ok(())
    }

    #[test]
    fn cold_restart_waits_for_recent_then_restores_one_committed_stack() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("float-{}", uuid::Uuid::new_v4()));
        let mut rt = studio()?;
        let mixer = detach(&mut rt, Panel::Mixer);
        let devices = detach(&mut rt, Panel::Devices);
        rt.state.layout.flush(&dir);
        rt.with_window(&devices, |w| {
            w.frame(0.);
            w.click("float-join-mixer");
            w.frame(0.016);
        })
        .unwrap();
        rt.frame(0.016);
        rt.with_window(&mixer, |w| {
            w.window_focus(true);
            w.frame(0.);
            for key in ["float-axis", "float-swap", "float-more"] {
                w.update(|s, _| s.layout.flush(&dir));
                assert!(!w.state.layout.dirty);
                w.click(key);
                w.frame(0.016);
                assert!(w.state.layout.dirty, "{key}");
            }
            // Quit mid-drag without explicitly saving a Compose preset.
            let (x, y) = w.find("float-divider").unwrap();
            w.pointer_down(x, y);
            w.pointer_move(x, y - 40.);
            w.frame(0.016);
            assert!(w.state.float_group.split.as_ref().unwrap().previewing());
        })
        .unwrap();
        rt.state.layout.flush(&dir);
        drop(rt);

        let mut rt = studio()?;
        rt.update(|s, _| {
            s.layout = crate::layout::Layout::load(&dir);
            s.layout.recents.entries.push(crate::recents::RecentEntry {
                path: fixture(),
                last_used_utc: String::new(),
                pinned: true,
            });
            s.welcome = Some(crate::welcome::State::default());
        });
        let demo = rt.state.session_id;
        restore_poll(&mut rt);
        restore_poll(&mut rt);
        assert!(rt.shared_window_keys().is_empty() && rt.state.float_handles.is_empty());
        assert!(!rt.state.layout.floats_restored && rt.state.layout.float_mixer);
        assert!(rt.find("welcome-recent-0").is_some());
        rt.click("welcome-recent-0");
        rt.frame(0.016);
        assert_ne!(rt.state.session_id, demo);
        let doc = rt.state.song.doc().clone();
        restore_poll(&mut rt);
        restore_poll(&mut rt);
        let new = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert_eq!(rt.shared_window_keys(), [new.as_str()]);
        assert!(!rt.state.layout.float_devices && Panel::Devices.floated(&rt.state));
        assert_eq!(rt.state.float_group.saved_ratio(), Some(5500));
        assert_eq!(rt.state.float_group.saved_arrangement(), Some((true, true)));
        rt.with_window(&new, |w| {
            w.frame(0.);
            let (_, y) = w.find("float-divider").unwrap();
            assert!(w.find("fx-track").unwrap().1 < y);
            assert!(w.find("mix-bank").unwrap().1 > y);
        })
        .unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn recent_row_hit_restores_one_host_and_keyboard_redock_survives_project_change()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = crate::Controller::create(&dir.path().join("Recent.rizz"))?;
        let mut rt = studio()?;
        let demo = rt.state.session_id;
        rt.update(|s, _| {
            s.layout.float_mixer_devices = Some(SavedGroup(GroupLayout::Joined {
                ratio_bp: 5500,
                vertical: false,
                swapped: true,
            }));
            s.layout.recents.entries.push(crate::recents::RecentEntry {
                path: project.clone(),
                last_used_utc: String::new(),
                pinned: true,
            });
            s.welcome = Some(crate::welcome::State::default());
        });
        restore_poll(&mut rt);
        assert!(rt.shared_window_keys().is_empty());
        // Hit the title side of the row, away from the pin/remove siblings.
        // Exercise the mounted scroller's coordinate path across two frames.
        rt.settle_all();
        rt.frame(0.016);
        let (cx, cy) = rt.find("welcome-recent-0").unwrap();
        let (x, y) = (cx - 96., cy - 10.);
        assert!((640.0..1280.).contains(&x) && (0.0..720.).contains(&y));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_ne!(rt.state.session_id, demo);
        assert_eq!(rt.state.song.ctl.source(), project.as_path());
        assert!(rt.state.welcome.is_none());
        restore_poll(&mut rt);
        restore_poll(&mut rt);
        let old = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert_eq!(rt.shared_window_keys(), [old.as_str()]);
        rt.with_window(&old, |w| {
            w.window_focus(true);
            w.frame(0.);
            assert!(w.find("float-divider").is_some());
            // Physical Ctrl+Shift+3 targets the joined child, not its host.
            let chord = KeyEvent {
                key: Key::Command('#'),
                mods: rune::Mods {
                    cmd: true,
                    shift: true,
                    ..Default::default()
                },
            };
            w.key_with(chord.clone(), rune::PhysicalKeyCode::Digit3, Some('3'));
            w.key_up(chord);
            w.frame(0.016);
            assert!(w.find("float-add-devices").is_some());
            assert!(!Panel::Devices.floated(&w.state));
        })
        .unwrap();
        reopen(&mut rt);
        restore_poll(&mut rt);
        let new = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert_ne!(old, new);
        assert_eq!(rt.shared_window_keys(), [new.as_str()]);
        assert!(rt.state.layout.float_mixer && !Panel::Devices.floated(&rt.state));
        assert!(rt.state.layout.float_mixer_devices == Some(SavedGroup(GroupLayout::Separate)));
        rt.with_window(&new, |w| {
            w.frame(0.);
            assert!(w.find("mix-bank").is_some() && w.find("float-divider").is_none());
        })
        .unwrap();
        Ok(())
    }

    #[test]
    fn joined_host_reveals_both_editors_below_native_minimum_and_recovers_ratio()
    -> anyhow::Result<()> {
        let mut rt = studio()?;
        rt.state.layout.float_mixer_devices = Some(SavedGroup(GroupLayout::Joined {
            ratio_bp: 5500,
            vertical: false,
            swapped: true,
        }));
        restore_poll(&mut rt);
        let mixer = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        rt.with_window(&mixer, |w| {
            w.window_focus(true);
            // 1280 × 720 at 200% after the native frame allowance. A normal
            // horizontal split needs at least 680 points, beyond that screen.
            for (size, scale, divider) in [
                ((1200., 640.), 1.25, 660.),
                ((624., 312.), 2., 380.),
                ((1200., 640.), 1.25, 660.),
            ] {
                w.set_viewport(size, scale);
                w.settle_all();
                w.frame(0.016);
                let (x, y) = w.find("float-divider").unwrap();
                assert!((x - divider).abs() <= 1. && y > 36. && y < size.1);
                assert!(w.find("fx-track").unwrap().0 < x);
                assert!(w.find("mix-bank").unwrap().0 > x);
                assert_eq!(w.state.float_group.saved_ratio(), Some(5500));
                assert_eq!(w.state.float_group.saved_arrangement(), Some((false, true)));
            }
        })
        .unwrap();
        Ok(())
    }

    #[test]
    fn quit_preserves_group_even_when_legacy_flags_are_reset() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let mixer = detach(&mut rt, Panel::Mixer);
        rt.with_window(&mixer, |w| {
            w.frame(0.);
            w.click("float-add-below");
            w.frame(0.016);
        })
        .unwrap();
        assert_eq!(
            rt.request_quit(rune::QuitReason::User),
            rune::QuitResponse::Quit
        );
        assert!(rt.state.layout.float_mixer);
        let mut layout = serde_json::to_value(&rt.state.layout)?;
        layout["float_mixer"] = false.into();
        layout["float_devices"] = false.into();
        drop(rt);

        let mut rt = studio()?;
        rt.state.layout = serde_json::from_value(layout)?;
        restore_poll(&mut rt);
        assert_eq!(rt.shared_window_keys().len(), 1);
        assert!(rt.state.layout.float_mixer && !rt.state.layout.float_devices);
        assert_eq!(
            rt.state.float_group.saved_arrangement(),
            Some((true, false))
        );
        Ok(())
    }

    #[test]
    fn welcome_keeps_legacy_compose_intent_but_redock_wins_on_restart() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("compose-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        std::fs::write(
            dir.join("workspace-compose-v1.json"),
            br#"{
            "version":1,"ratio_bp":5000,"left":"notes","height":400,
            "browser":false,"browser_width":240,"mixer_devices_ratio":6137,
            "mixer_devices_arrangement":[true,false]
        }"#,
        )?;
        let mut rt = studio()?;
        rt.update(|s, _| {
            s.paths.local = dir.clone();
            crate::workspace::restore_startup(s);
            s.welcome = Some(crate::welcome::State::default());
        });
        restore_poll(&mut rt);
        assert!(rt.shared_window_keys().is_empty());
        rt.click("welcome-enter");
        restore_poll(&mut rt);
        assert_eq!(rt.state.float_group.saved_ratio(), Some(6137));
        let mixer = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert!(rt.request_close_window(&mixer));
        rt.state.layout.flush(&dir);
        drop(rt);

        let mut rt = studio()?;
        rt.update(|s, _| {
            s.paths.local = dir.clone();
            s.layout = crate::layout::Layout::load(&dir);
            crate::workspace::restore_startup(s);
        });
        restore_poll(&mut rt);
        assert!(crate::workspace::active(&rt.state));
        assert!(rt.shared_window_keys().is_empty());
        assert!(!Panel::Mixer.floated(&rt.state) && !Panel::Devices.floated(&rt.state));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn invalid_group_is_local_to_the_split() -> anyhow::Result<()> {
        for broken in [
            serde_json::json!({"joined":{"ratio_bp":10000,"vertical":true,"swapped":false}}),
            serde_json::json!({"joined":{"ratio_bp":"invalid"}}),
            serde_json::json!({"future":42}),
        ] {
            let layout: crate::layout::Layout = serde_json::from_value(serde_json::json!({
                "audio_device_id":"retained", "float_mixer":true, "float_mixer_devices":broken,
            }))?;
            assert_eq!(layout.audio_device_id.as_deref(), Some("retained"));
            assert!(
                layout.float_mixer
                    && layout.float_mixer_devices == Some(SavedGroup(GroupLayout::Separate))
            );
        }
        Ok(())
    }

    #[test]
    fn late_editor_close_cannot_cancel_the_reopened_projects_fade() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let old = detach(&mut rt, Panel::Editor);
        let edit_fade = |w: &mut Runtime<Studio>, value: &str| {
            w.window_focus(true);
            w.frame(0.);
            w.click("inspector-fade-out");
            w.frame(0.016);
            w.paste(value);
            w.frame(0.016);
            assert_eq!(w.state.edit.fade_entry.as_ref().unwrap().edit.text, value);
        };
        rt.with_window(&old, |w| edit_fade(w, "101")).unwrap();
        reopen(&mut rt);
        assert!(rt.state.edit.fade_entry.is_none());
        let new = rt.state.float_handles[Panel::Editor.key()].key().to_owned();
        assert_ne!(new, old);
        assert_eq!(rt.shared_window_keys(), [new.as_str()]);
        let doc = rt.state.song.doc().clone();
        rt.with_window(&new, |w| {
            edit_fade(w, "204");
            w.update(|s, _| close_key(s, Some(&old)));
            w.frame(0.016);
            assert_eq!(w.state.edit.fade_entry.as_ref().unwrap().edit.text, "204");
            assert!(w.state.layout.float_editor);
        })
        .unwrap();
        assert!(rt.request_close_window(&new));
        assert!(rt.state.edit.fade_entry.is_none());
        assert!(!rt.state.layout.float_editor);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn browser_replacement_drops_search_focus_and_hands_polling_to_one_generation()
    -> anyhow::Result<()> {
        let mut rt = studio()?;
        let old = detach(&mut rt, Panel::Browser);
        rt.with_window(&old, |w| {
            w.window_focus(true);
            w.frame(0.);
            w.click("browser-search");
            w.frame(0.016);
            w.paste("old search");
            w.frame(0.016);
            assert_eq!(crate::browser::search_edit(&w.state).text, "old search");
        })
        .unwrap();
        reopen(&mut rt);
        let new = rt.state.float_handles[Panel::Browser.key()]
            .key()
            .to_owned();
        assert_ne!(new, old);
        assert!(Panel::from_window_key(Some(&new)) == Some(Panel::Browser));
        assert!(!owns(&rt.state, Panel::Browser, Some(&old)));
        assert!(owns(&rt.state, Panel::Browser, Some(&new)));
        rt.with_window(&new, |w| {
            w.frame(0.);
            w.update(|s, tx| {
                assert!(!tx.focus_within("browser-search"));
                close_key(s, Some(&old));
                float(s, Panel::Browser, tx);
            });
            assert!(crate::browser::search_edit(&w.state).text.is_empty());
        })
        .unwrap();
        assert_eq!(rt.shared_window_keys(), [new.as_str()]);
        assert!(rt.state.layout.float_browser);
        assert!(rt.request_close_window(&new));
        assert!(!rt.state.layout.float_browser);
        assert!(!owns(&rt.state, Panel::Browser, Some(&new)));
        Ok(())
    }

    #[test]
    fn project_replacement_discards_live_split_drag_and_late_close_cannot_cancel_new_edit()
    -> anyhow::Result<()> {
        let mut rt = studio()?;
        let old = detach(&mut rt, Panel::Mixer);
        rt.with_window(&old, |w| {
            w.window_focus(true);
            w.frame(0.);
            w.click("float-add-below");
            w.frame(0.016);
            w.click("float-more");
            w.frame(0.016);
            let (x, y) = w.find("float-divider").unwrap();
            w.pointer_down(x, y);
            w.pointer_move(x, y - 54.);
            w.frame(0.016);
            assert!(w.state.float_group.split.as_ref().unwrap().previewing());
        })
        .unwrap();
        reopen(&mut rt);
        let new = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert_ne!(new, old);
        assert_eq!(rt.shared_window_keys(), [new.as_str()]);
        assert_eq!(rt.state.float_group.saved_ratio(), Some(5500));
        assert_eq!(
            rt.state.float_group.saved_arrangement(),
            Some((true, false))
        );
        assert!(!rt.state.float_group.split.as_ref().unwrap().previewing());
        let before = rt.state.song.doc().master().volume_db().get();
        rt.with_window(&new, |w| {
            w.window_focus(true);
            w.frame(0.);
            let (x, y) = w.find("mix-volume-master").unwrap();
            w.pointer_down(x, y);
            w.pointer_move(x, y + 24.);
            w.frame(0.016);
            w.update(|s, _| close_key(s, Some(&old)));
            w.pointer_up(x, y + 40.);
            w.frame(0.016);
        })
        .unwrap();
        assert!(rt.state.song.doc().master().volume_db().get() < before);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(rt.state.song.doc().master().volume_db().get(), before);
        assert!(rt.state.float_group.joined());
        Ok(())
    }

    #[test]
    fn releasing_an_old_master_fader_cannot_write_the_reopened_song() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let old = detach(&mut rt, Panel::Mixer);
        let (x, y) = rt
            .with_window(&old, |w| {
                w.window_focus(true);
                w.frame(0.);
                w.click("float-add-below");
                w.frame(0.016);
                let (x, y) = w.find("mix-volume-master").unwrap();
                w.pointer_down(x, y);
                w.pointer_move(x, y + 24.);
                w.frame(0.016);
                assert!(w.pressing());
                (x, y)
            })
            .unwrap();
        reopen(&mut rt);
        let new = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        let doc = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        assert!(rt.with_window(&old, |_| ()).is_none());
        rt.with_window(&new, |w| {
            w.frame(0.);
            assert!(!w.pressing());
            w.pointer_up(x, y + 40.);
            w.frame(0.016);
        })
        .unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn replacement_drops_devices_press_and_honours_a_queued_mixer_redock() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let mixer = detach(&mut rt, Panel::Mixer);
        let devices = detach(&mut rt, Panel::Devices);
        let (x, y) = rt
            .with_window(&devices, |w| {
                w.window_focus(true);
                w.frame(0.);
                let (x, y) = w.find("fx-next-track").unwrap();
                w.pointer_down(x, y);
                (x, y)
            })
            .unwrap();
        let previous = rt.state.session_id;
        rt.update(|s, tx| {
            crate::float::toggle_float(s, Panel::Mixer, tx);
            s.request(crate::Transition::Open(fixture()), tx);
        });
        rt.frame(0.016);
        assert_ne!(rt.state.session_id, previous);
        assert!(!rt.state.layout.float_mixer);
        let new = rt.state.float_handles[Panel::Devices.key()]
            .key()
            .to_owned();
        assert_ne!(new, devices);
        assert_eq!(rt.shared_window_keys(), [new.as_str()]);
        let selected = rt.state.track;
        rt.with_window(&new, |w| {
            w.frame(0.);
            w.pointer_up(x, y);
            w.update(|s, _| {
                close_key(s, Some(&mixer));
                close_key(s, Some(&devices));
            });
            w.frame(0.016);
        })
        .unwrap();
        assert_eq!(rt.state.track, selected);
        assert!(rt.state.layout.float_devices);
        Ok(())
    }

    #[test]
    fn startup_restores_one_group_and_close_consumes_it_permanently() -> anyhow::Result<()> {
        let mut rt = studio()?;
        rt.update(|s, tx| {
            s.layout.float_mixer = true;
            s.float_group.request_arrangement(true, true);
            s.float_group.request_restore(6137);
            assert_eq!(s.float_group.saved_ratio(), None);
            assert_eq!(s.float_group.saved_arrangement(), None);
            assert!(!Panel::Devices.floated(s));
            super::super::restore_floats_with(s, tx, || false);
        });
        rt.frame(0.016);
        let mixer = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert_eq!(rt.shared_window_keys(), [mixer.as_str()]);
        assert!(Panel::Devices.floated(&rt.state));
        assert!(!rt.state.layout.float_devices);
        assert_eq!(rt.state.float_group.saved_ratio(), Some(6137));
        assert_eq!(rt.state.float_group.saved_arrangement(), Some((true, true)));
        rt.with_window(&mixer, |w| {
            w.frame(0.);
            assert!(w.find("float-divider").is_some());
            assert!(w.find("mix-bank").is_some() && w.find("fx-track").is_some());
        })
        .unwrap();
        assert!(rt.request_close_window(&mixer));
        rt.update(super::super::restore_floats);
        rt.frame(0.016);
        assert!(rt.shared_window_keys().is_empty());
        assert_eq!(rt.state.float_group.saved_ratio(), None);
        assert_eq!(rt.state.float_group.saved_arrangement(), None);
        assert!(!Panel::Mixer.floated(&rt.state) && !Panel::Devices.floated(&rt.state));
        Ok(())
    }

    #[test]
    fn suppressed_or_already_consumed_startup_cannot_retry() -> anyhow::Result<()> {
        let mut rt = studio()?;
        rt.update(|s, tx| {
            s.layout.float_mixer = true;
            s.float_group.request_restore(6000);
            super::super::restore_floats_with(s, tx, || true);
            assert!(s.float_group.pending_ratio.is_none());
            assert!(!s.layout.float_mixer);
            s.layout.float_mixer = true;
            s.float_group.request_restore(5500);
            super::super::restore_floats_with(s, tx, || false);
            assert!(s.float_group.pending_ratio.is_none());
        });
        rt.frame(0.016);
        assert!(rt.shared_window_keys().is_empty());
        assert_eq!(rt.state.float_group.saved_ratio(), None);
        assert!(!Panel::Devices.floated(&rt.state));
        Ok(())
    }

    #[test]
    fn standalone_devices_precedes_a_conflicting_startup_group() -> anyhow::Result<()> {
        let mut rt = studio()?;
        rt.update(|s, tx| {
            s.layout.float_mixer = true;
            s.layout.float_devices = true;
            s.float_group.request_restore(5250);
            super::super::restore_floats_with(s, tx, || false);
        });
        rt.frame(0.016);
        assert_eq!(rt.shared_window_keys().len(), 2);
        assert_eq!(rt.state.float_group.saved_ratio(), None);
        let mixer = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
        assert!(rt.request_close_window(&mixer));
        assert!(rt.state.layout.float_devices);
        assert_eq!(rt.shared_window_keys().len(), 1);
        Ok(())
    }

    #[test]
    fn stack_swap_cancel_vertical_drag_and_rotate_in_place() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let mixer = detach(&mut rt, Panel::Mixer);
        rt.with_window(&mixer, |w| {
            w.window_focus(true);
            w.frame(0.);
            w.click("float-add-below");
            w.frame(0.016);
            assert_eq!(w.state.float_group.saved_arrangement(), Some((true, false)));
            let (x, y) = w.find("float-divider").unwrap();
            w.pointer_down(x, y);
            w.pointer_move(x, y + 58.);
            w.frame(0.016);
            assert!(w.find("float-divider").unwrap().1 > y);
            w.key(KeyEvent::from(Key::Escape));
            w.key_up(KeyEvent::from(Key::Escape));
            w.pointer_up(x, y + 58.);
            w.frame(0.016);
            assert_eq!(w.find("float-divider").unwrap().1, y);
            assert_eq!(w.state.float_group.saved_ratio(), Some(5000));
            w.click("float-swap");
            w.frame(0.016);
            assert_eq!(w.state.float_group.saved_arrangement(), Some((true, true)));
            assert!(w.find("fx-track").unwrap().1 < y);
            w.click("float-more");
            w.frame(0.016);
            assert_eq!(w.state.float_group.saved_ratio(), Some(5500));
            w.click("float-axis");
            w.frame(0.016);
            assert_eq!(w.state.float_group.saved_arrangement(), Some((false, true)));
            assert!(w.find("fx-track").unwrap().0 < w.find("float-divider").unwrap().0);
            w.click("float-balance");
            w.frame(0.016);
            assert_eq!(w.state.float_group.saved_ratio(), Some(5000));
        })
        .unwrap();
        assert_eq!(rt.shared_window_keys(), [mixer.as_str()]);
        Ok(())
    }

    #[test]
    fn bottom_recovery_returns_only_joined_devices_to_the_selected_tab() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let mixer = detach(&mut rt, Panel::Mixer);
        rt.with_window(&mixer, |w| {
            w.frame(0.);
            w.click("float-add-devices");
            w.frame(0.016);
            assert!(w.find("fx-track").is_some());
        })
        .unwrap();
        rt.update(|s, _| {
            s.layout.bottom_open = false;
            crate::bottom::select(s, crate::layout::BottomTab::Devices);
        });
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.find("fx-track").is_none());
        rt.click("bottom-redock");
        rt.frame(0.016);
        assert!(rt.find("fx-track").is_some());
        assert!(rt.find("bottom-redock").is_none());
        assert_eq!(rt.shared_window_keys(), [mixer.as_str()]);
        assert_eq!(rt.state.float_group.saved_ratio(), None);
        assert!(rt.state.layout.float_mixer_devices == Some(SavedGroup(GroupLayout::Separate)));
        rt.with_window(&mixer, |w| {
            w.frame(0.016);
            assert!(w.find("mix-bank").is_some() && w.find("fx-track").is_none());
        })
        .unwrap();
        Ok(())
    }

    #[test]
    fn page_recovery_docks_the_mixer_group_without_closing_browser() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let browser = detach(&mut rt, Panel::Browser);
        let mixer = detach(&mut rt, Panel::Mixer);
        rt.with_window(&mixer, |w| {
            w.frame(0.);
            w.click("float-add-below");
            w.frame(0.016);
        })
        .unwrap();
        assert!(rt.state.float_group.joined());
        rt.update(|s, _| s.switch(crate::Page::Mixer));
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.find("float-focus").is_some() && rt.find("mix-bank").is_none());
        rt.click("page-redock");
        rt.frame(0.016);
        restore_poll(&mut rt);
        assert_eq!(rt.shared_window_keys(), [browser.as_str()]);
        assert!(Panel::Browser.floated(&rt.state));
        assert!(!Panel::Mixer.floated(&rt.state) && !Panel::Devices.floated(&rt.state));
        assert!(rt.find("mix-bank").is_some() && rt.find("page-redock").is_none());
        Ok(())
    }

    #[test]
    fn one_shared_window_resizes_and_redocks_only_the_remaining_children() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let first = detach(&mut rt, Panel::Mixer);
        rt.with_window(&first, |w| {
            w.window_focus(true);
            w.frame(0.);
            w.click("float-add-devices");
            w.frame(0.016);
            assert!(w.find("mix-bank").is_some() && w.find("fx-track").is_some());
            w.update(|_, tx| tx.focus("float-divider", true));
            let before = w.find("float-divider").unwrap().0;
            let right = KeyEvent::from(Key::Right);
            w.key(right.clone());
            w.key_up(right);
            w.frame(0.016);
            let (x, y) = w.find("float-divider").unwrap();
            assert!(x > before);
            w.pointer_down(x, y);
            w.pointer_move(x - 56., y);
            w.frame(0.016);
            w.pointer_up(x - 56., y);
            w.frame(0.016);
            assert!(w.find("float-divider").unwrap().0 < before);
        })
        .unwrap();
        assert!(Panel::Devices.floated(&rt.state));
        assert!(!rt.state.layout.float_devices);
        rt.update(|s, tx| float(s, Panel::Devices, tx));
        rt.frame(0.016);
        assert_eq!(rt.shared_window_keys(), [first.as_str()]);
        rt.with_window(&first, |w| {
            w.frame(0.016);
            w.click("float-redock-devices");
            w.frame(0.016);
            assert!(w.find("mix-bank").is_some() && w.find("fx-track").is_none());
        })
        .unwrap();
        assert!(!Panel::Devices.floated(&rt.state));
        assert!(rt.request_close_window(&first));
        assert!(!rt.state.layout.float_mixer && rt.state.float_handles.is_empty());

        let next = detach(&mut rt, Panel::Mixer);
        assert_ne!(first, next);
        rt.with_window(&next, |w| {
            w.frame(0.);
            w.click("float-add-devices");
            w.frame(0.016);
        })
        .unwrap();
        rt.update(|s, _| close_key(s, Some(&first)));
        assert!(rt.state.float_group.joined() && rt.state.layout.float_mixer);
        assert!(rt.request_close_window(&next));
        assert!(!Panel::Devices.floated(&rt.state));
        assert!(!rt.state.layout.float_mixer && rt.state.float_handles.is_empty());
        Ok(())
    }

    #[test]
    fn mixer_cannot_steal_or_close_a_standalone_devices_window() -> anyhow::Result<()> {
        let mut rt = studio()?;
        let devices = detach(&mut rt, Panel::Devices);
        let mixer = detach(&mut rt, Panel::Mixer);
        rt.with_window(&mixer, |w| {
            w.frame(0.);
            w.click("float-add-devices");
            w.frame(0.016);
            assert!(w.find("fx-track").is_none());
        })
        .unwrap();
        assert!(!rt.state.float_group.joined());
        assert!(rt.request_close_window(&mixer));
        assert_eq!(rt.shared_window_keys(), [devices.as_str()]);
        assert!(rt.state.layout.float_devices);
        Ok(())
    }
}
