//! Contextual popup menus for arrangement and browser surfaces.
//!
//! The presentation and interaction contract intentionally mirrors
//! `menus.rs`: one flat menu with separators, trailing shortcut hints,
//! disabled-but-discoverable items, roving keyboard focus, wrapping arrows,
//! Enter/Space activation, Escape and outside-press dismissal, and the same
//! scale/fade presence motion. The implementation is separate because context
//! menus are anchored at the pointer inside a clipped workspace surface rather
//! than below a menu-bar trigger.
use super::super::{Palette, Studio};
use rune::{Align, El, Key, Side, Transition, Tx, el};
use std::{
    cell::Cell,
    path::PathBuf,
    sync::{Arc, Weak},
};

const ROW: f32 = 28.;
const SEP: f32 = 9.;
const PAD: f32 = 6.;
const WIDTH: f32 = 252.;

pub(crate) const OPEN_SAMPLE: &str = "ctx-clip-sampler";
pub(crate) const SLICE_PADS: &str = "ctx-clip-slice-pads";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Arrange,
    Browser,
}

/// What a context menu applies to. Clip and track actions intentionally use
/// the arrangement selection made when the menu opens; browser rows carry
/// their own path because opening a folder row can navigate the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Clip(Option<Arc<crate::art::SplitRead>>),
    Track,
    Empty {
        lane: Option<usize>,
        tick: i64,
    },
    Browser {
        path: PathBuf,
        project: Option<crate::browser::ProjectAudio>,
        is_dir: bool,
        audio: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Open {
    pub surface: Surface,
    pub target: Target,
    sample: Result<SampleRead, &'static str>,
    anchor: [f32; 2],
    return_focus: String,
}

// A split preview doesn't exist when the playhead is outside the clip. Bind
// the sampler independently and don't keep a replaced document or PCM alive.
#[derive(Clone, Debug)]
struct SampleRead {
    session: rizz_core::ProjectId,
    document: Weak<rizz_core::Document>,
    revision: u64,
    clip: rizz_core::ClipId,
    range: Option<crate::time_selection::Span>,
    pcm: Weak<rizz_media::DecodedBuffer>,
}

impl SampleRead {
    fn capture(s: &Studio) -> Result<Self, &'static str> {
        let clip = s.selected().ok_or("Select one audio clip")?;
        if !single_clip(s, clip.id()) {
            return Err("Select one audio clip");
        }
        // Reject even malformed recipes: their backing media isn't the sound
        // the musician selected. No file reads or audio jobs on menu open.
        if let Some(raw) = clip.passthrough().as_json() {
            let fields: serde_json::Value =
                serde_json::from_str(raw).map_err(|_| "Check the clip metadata")?;
            if fields.get("org.rizzdaw.pattern").is_some()
                || fields.get("org.rizzdaw.rack").is_some()
            {
                return Err("Select audio or print the pattern");
            }
        }
        let range = crate::timeline_tools::selection(s);
        if range.is_some_and(|r| r.start < clip.start().get() || r.end > clip.end().get()) {
            return Err("Select a range inside the clip");
        }
        let ctl = &s.song.ctl;
        let track = s.song.doc().tracks().get(s.track).ok_or("Select a track")?;
        if ctl.track_locked(track.id()).unwrap_or(true) {
            return Err("Unlock the track first");
        }
        if rizz_engine::freeze::is_frozen(track) {
            return Err("Thaw the track first");
        }
        let pcm = ctl
            .native_audio(clip.media())
            .ok_or("Relink the audio first")?;
        // Shares the sampler's lock, freeze, format, trim and native bounds checks.
        ctl.sampler_bank_draft(clip.id(), range.map(|r| r.start..r.end))
            .map_err(|_| "Check clip lock, length or format")?;
        Ok(Self {
            session: s.session_id,
            document: Arc::downgrade(s.song.doc()),
            revision: ctl.document_revision(),
            clip: clip.id(),
            range,
            pcm: Arc::downgrade(&pcm),
        })
    }

    fn current(&self, s: &Studio) -> bool {
        s.page == crate::Page::Arrange
            && self.session == s.session_id
            && self.document.ptr_eq(&Arc::downgrade(s.song.doc()))
            && self.revision == s.song.ctl.document_revision()
            && self.range == crate::timeline_tools::selection(s)
            && single_clip(s, self.clip)
            && s.selected()
                .filter(|c| c.id() == self.clip)
                .and_then(|c| s.song.ctl.native_audio(c.media()))
                .is_some_and(|pcm| self.pcm.ptr_eq(&Arc::downgrade(&pcm)))
    }
}

fn single_clip(s: &Studio, clip: rizz_core::ClipId) -> bool {
    s.edit.group.is_empty() || (s.edit.group.len() == 1 && s.edit.group.contains(&clip))
}

pub struct State {
    open: Option<Arc<Open>>,
    hot: usize,
    scroll: f32,
    viewport: Cell<f32>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: None,
            hot: 0,
            scroll: 0.,
            viewport: Cell::new(200.),
        }
    }
}

impl State {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
    pub fn open_target(&self) -> Option<&Target> {
        self.open.as_ref().map(|open| &open.target)
    }
    pub(crate) fn sample_status(&self, s: &Studio) -> Result<(), &'static str> {
        let Some(open) = &self.open else {
            // Commands and post-dismissal activation recheck the native source.
            return SampleRead::capture(s).map(drop);
        };
        let source = open.sample.as_ref().map_err(|&reason| reason)?;
        if source.current(s) {
            Ok(())
        } else {
            Err("Selection changed · reopen menu")
        }
    }
}

pub fn close(s: &mut Studio) {
    if s.edit.context.is_open() {
        s.edit.context.open = None;
    }
}

/// Dismiss the open menu. Keyboard dismissal returns focus to the surface or
/// row that opened it, matching the menu bar's focus-restoration contract.
pub fn dismiss(s: &mut Studio, tx: &mut Tx, ring: bool) {
    if let Some(open) = s.edit.context.open.take() {
        tx.return_focus(open.return_focus.clone(), ring);
        tx.instant();
    }
}

pub(crate) fn blocked(s: &Studio) -> bool {
    s.prompt.is_some() || s.commands.is_open() || s.dock.modal() || s.link.open
}

/// Open a context menu at surface-local `anchor`. Opening is deliberately
/// rejected while a blocking prompt, palette or modal owns input; an open
/// menu-bar menu yields to the more specific contextual menu.
pub fn open(
    s: &mut Studio,
    surface: Surface,
    target: Target,
    anchor: [f32; 2],
    return_focus: impl Into<String>,
    tx: &mut Tx,
) -> bool {
    if blocked(s) {
        return false;
    }
    s.menus.close();
    let sample = match (surface, &target) {
        (Surface::Arrange, Target::Clip(_)) => SampleRead::capture(s),
        _ => Err("Select one audio clip"),
    };
    s.edit.context = State {
        open: Some(Arc::new(Open {
            surface,
            target,
            sample,
            anchor,
            return_focus: return_focus.into(),
        })),
        ..Default::default()
    };
    tx.instant();
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Action,
    Check(bool),
}

#[derive(Clone, Debug)]
pub struct Item {
    key: &'static str,
    label: String,
    shortcut: &'static str,
    role: Role,
    enabled: bool,
}

#[derive(Clone, Debug)]
pub enum Entry {
    Item(Item),
    Separator,
}

impl Entry {
    fn height(&self) -> f32 {
        match self {
            Self::Item(item) => ROW + 15. * item.label.lines().skip(1).count() as f32,
            Self::Separator => SEP,
        }
    }

    pub fn item(
        key: &'static str,
        label: impl Into<String>,
        shortcut: &'static str,
        enabled: bool,
    ) -> Self {
        Entry::Item(Item {
            key,
            label: label.into(),
            shortcut,
            role: Role::Action,
            enabled,
        })
    }
    pub fn check(
        key: &'static str,
        label: impl Into<String>,
        shortcut: &'static str,
        on: bool,
    ) -> Self {
        Entry::Item(Item {
            key,
            label: label.into(),
            shortcut,
            role: Role::Check(on),
            enabled: true,
        })
    }
    pub fn separator() -> Self {
        Entry::Separator
    }
}

pub type Entries = fn(&Studio) -> Vec<Entry>;
pub type Execute = fn(&mut Studio, &mut Tx, &str, &Target);

fn item_index(entries: &[Entry], key: &str) -> Option<usize> {
    entries.iter().position(|entry| match entry {
        Entry::Item(item) => item.key == key,
        Entry::Separator => false,
    })
}

/// Vertical geometry of one entry in unscaled points: top edge and height.
fn entry_y(entries: &[Entry], index: usize) -> (f32, f32) {
    let mut y = PAD;
    for (i, entry) in entries.iter().enumerate() {
        let height = entry.height();
        if i == index {
            return (y, height);
        }
        y += height;
    }
    (y, 0.)
}

fn content_height(entries: &[Entry]) -> f32 {
    PAD + entries.iter().map(Entry::height).sum::<f32>()
}

fn item_keys(entries: &[Entry]) -> Vec<&'static str> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Item(item) => Some(item.key),
            Entry::Separator => None,
        })
        .collect()
}

fn focus_item(s: &mut Studio, tx: &mut Tx, entries: Entries, target: usize) {
    let list = entries(s);
    let keys = item_keys(&list);
    if keys.is_empty() {
        return;
    }
    let next = target.min(keys.len() - 1);
    s.edit.context.hot = next;
    let key = keys[next];
    tx.focus(key, true);
    if let Some(index) = item_index(&list, key) {
        let (top, height) = entry_y(&list, index);
        let view = s.edit.context.viewport.get();
        let scroll = s.edit.context.scroll;
        if top < scroll + PAD {
            s.edit.context.scroll = (top - PAD).max(0.);
        } else if top + height > scroll + view {
            s.edit.context.scroll = top + height - view;
        }
    }
    tx.instant();
}

fn activate(s: &mut Studio, tx: &mut Tx, key: &'static str, execute: Execute, owner: &Arc<Open>) {
    // A second right-click can replace the menu before a mounted row fires.
    if !s
        .edit
        .context
        .open
        .as_ref()
        .is_some_and(|open| Arc::ptr_eq(open, owner))
    {
        return;
    }
    if matches!(key, OPEN_SAMPLE | SLICE_PADS)
        && let Err(reason) = s.edit.context.sample_status(s)
    {
        s.notice = reason.into();
        dismiss(s, tx, true);
        return;
    }
    close(s);
    tx.instant();
    execute(s, tx, key, &owner.target);
}

fn activate_hot(
    s: &mut Studio,
    tx: &mut Tx,
    entries: Entries,
    execute: Execute,
    owner: &Arc<Open>,
) {
    let list = entries(s);
    let keys = item_keys(&list);
    if let Some(key) = keys.get(s.edit.context.hot).copied() {
        let enabled = list.iter().any(|entry| match entry {
            Entry::Item(item) => item.key == key && item.enabled,
            Entry::Separator => false,
        });
        if enabled {
            activate(s, tx, key, execute, owner);
        }
    }
}

/// Arrow stepping wraps; Home/End and the page keys clamp through the wrap,
/// exactly as the menu bar's dropdowns do.
fn step_focus(s: &mut Studio, tx: &mut Tx, entries: Entries, step: isize) {
    let count = item_keys(&entries(s)).len();
    if count == 0 {
        return;
    }
    let n = count as isize;
    let hot = s.edit.context.hot.min(count - 1) as isize;
    let next = (hot + step).rem_euclid(n) as usize;
    focus_item(s, tx, entries, next);
}

/// Render the open menu for `surface`. The caller mounts the returned layer as
/// the last child of that surface. A zero-size anchor marks the pointer in
/// surface coordinates; the popup itself is positioned by Rune's anchored
/// overlay machinery, flipped and clamped inside the named workspace boundary.
#[allow(clippy::too_many_arguments)]
pub fn overlay(
    s: &Studio,
    p: &Palette,
    surface: Surface,
    boundary: &'static str,
    layer_size: (f32, f32),
    entries: Entries,
    execute: Execute,
) -> El {
    let Some(open) = s
        .edit
        .context
        .open
        .as_ref()
        .filter(|open| open.surface == surface)
    else {
        return el().key(match surface {
            Surface::Arrange => "ctx-arrange-layer",
            Surface::Browser => "ctx-browser-layer",
        });
    };
    let u = p.scale;
    let anchor_key = match surface {
        Surface::Arrange => "ctx-arrange-anchor",
        Surface::Browser => "ctx-browser-anchor",
    };
    let list = entries(s);
    let content = content_height(&list) * u;
    let avail = (layer_size.1 - 16. * u).max(120. * u);
    let height = content.min(avail);
    s.edit.context.viewport.set(height / u);
    let max_scroll = (content - height).max(0.) / u;
    let scroll = s.edit.context.scroll.clamp(0., max_scroll);

    let anchor = el()
        .key(anchor_key)
        .absolute(open.anchor[0], open.anchor[1])
        .size(1., 1.)
        .a11y_hidden();

    let owner = open.clone();
    let mut popup = el()
        .key("ctx-menu-popup")
        .role("menu")
        .label("Context menu")
        .on_press(|_: &mut Studio, _: &mut Tx| {})
        .modal_tx(true, |s: &mut Studio, tx: &mut Tx| dismiss(s, tx, false))
        .modal_secondary_repost(true)
        .modal_wheel_outside(true)
        .size(WIDTH * u, height)
        .fill(p.panel)
        .radius(7. * u)
        .border(1., p.grid)
        .clip_rounded(7. * u)
        .shadow(8., 24., p.bg.alpha(0.5))
        .anchored_fit(anchor_key, Side::Bottom, Align::Start, 0.)
        .anchored_in(boundary)
        .anchored_margin(6. * u)
        .transition(
            Transition::scale_anchor(0.97, rune::Vec2::new(0.15, 0.0))
                .combined(Transition::opacity()),
        )
        .transition_motion(
            rune::Curve::tween(0.11, rune::Easing::EASE_OUT),
            rune::Curve::tween(0.07, rune::Easing::EASE_IN),
        )
        .on_wheel(move |s: &mut Studio, ev, tx| {
            if ev.cancelled {
                return true;
            }
            let step = ev.ticks.map_or(ev.dy / u, |ticks| ticks * ROW);
            let list = entries(s);
            let max = (content_height(&list) - s.edit.context.viewport.get()).max(0.);
            let next = (s.edit.context.scroll - step).clamp(0., max);
            if next != s.edit.context.scroll {
                s.edit.context.scroll = next;
                tx.instant();
            }
            true
        })
        .key_layer(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.alt {
                return false;
            }
            match ev.key {
                Key::Enter => activate_hot(s, tx, entries, execute, &owner),
                Key::Text(ref key) if key == " " => activate_hot(s, tx, entries, execute, &owner),
                Key::Down => step_focus(s, tx, entries, 1),
                Key::Up => step_focus(s, tx, entries, -1),
                Key::Home => focus_item(s, tx, entries, 0),
                Key::End => focus_item(s, tx, entries, usize::MAX),
                Key::PageDown => step_focus(s, tx, entries, 8),
                Key::PageUp => step_focus(s, tx, entries, -8),
                _ => return false,
            }
            true
        });

    for (index, entry) in list.iter().enumerate() {
        let Entry::Item(item) = entry else {
            let (top, _) = entry_y(&list, index);
            popup = popup.child(
                el().size((WIDTH - 20.) * u, 1.)
                    .absolute(10. * u, (top + SEP / 2. - scroll) * u)
                    .fill(p.grid),
            );
            continue;
        };
        let (top, item_height) = entry_y(&list, index);
        let y = (top - scroll) * u;
        if y + item_height * u < 0. || y > height {
            continue;
        }
        let key = item.key;
        let shortcut = crate::commands::shortcut(item.shortcut);
        let (role, checked) = match item.role {
            Role::Action => ("menuitem", None),
            Role::Check(on) => ("menuitemcheckbox", Some(on)),
        };
        let mut row = el()
            .key(key)
            .role(role)
            .label(if shortcut.is_empty() {
                item.label.clone()
            } else {
                format!("{} {shortcut}", item.label)
            })
            .size((WIDTH - 12.) * u, (item_height - 4.) * u)
            .radius(4. * u)
            .focusable(true)
            .aria_disabled(!item.enabled)
            .hover_fill(if item.enabled {
                p.accent.alpha(0.16)
            } else {
                p.panel
            })
            .focus_fill(if item.enabled {
                p.accent.alpha(0.22)
            } else {
                p.grid.alpha(0.35)
            })
            .on_focus_change(move |s: &mut Studio, focused, _| {
                if focused {
                    let keys = item_keys(&entries(s));
                    if let Some(pos) = keys.iter().position(|candidate| *candidate == key) {
                        s.edit.context.hot = pos;
                    }
                }
            })
            .on_hover_change(move |_: &mut Studio, hovering, tx| {
                if hovering {
                    tx.focus(key, false);
                }
            })
            .on_mount(move |_: &mut Studio, tx| {
                if index == 0 {
                    tx.focus(key, false);
                }
            });
        if let Some(on) = checked {
            row = row.checked(on);
        }
        if item.enabled {
            let owner = open.clone();
            row = row
                .on_press(move |s: &mut Studio, tx: &mut Tx| activate(s, tx, key, execute, &owner));
        }
        let ink = if item.enabled { p.ink } else { p.dim };
        // As in the menu bar, the check column is reserved even for action
        // items so labels align across the whole menu.
        let mut children = el().size((WIDTH - 12.) * u, (item_height - 4.) * u);
        if checked == Some(true) {
            children = children.child(p.label("✓", 12., 700., p.accent).absolute(6. * u, 4. * u));
        }
        let (sc_x, max_chars) = crate::menus::hint_layout(WIDTH, &shortcut);
        for (i, line) in item.label.lines().enumerate() {
            let label = if i == 0 {
                p.label(crate::art::short(line, max_chars), 12.5, 550., ink)
            } else {
                p.label(line, 10.5, 500., p.dim)
            };
            children = children.child(label.absolute(22. * u, (5. + i as f32 * 15.) * u));
        }
        if !shortcut.is_empty() {
            children = children.child(
                p.label(shortcut, 10.5, 550., p.dim)
                    .absolute(sc_x * u, 7. * u),
            );
        }
        popup = popup.child(row.child(children.absolute(0., 0.)).absolute(6. * u, y));
    }

    el().key(match surface {
        Surface::Arrange => "ctx-arrange-layer",
        Surface::Browser => "ctx-browser-layer",
    })
    .absolute(0., 0.)
    .size(layer_size.0, layer_size.1)
    .child(anchor)
    .child(popup)
}
