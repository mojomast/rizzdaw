//! Paged Forge scalar editor. Only navigation lives here; the bound draft is
//! the source of both the readouts and the next keyboard/wheel increment.
use super::super::{Studio, fx};
use super::dock::{self, Dock, Gesture};
use rizz_dsp::forge::params::{DESCRIPTORS, Descriptor};
use rizz_vm::forge::control::{
    ControlSection, ScalarControl, ScalarTransaction, control_section, knob_position_delta, parse,
    position, readout,
};
use rizz_vm::forge::{Draft, Target};
use rizzdaw_rune::design::{CAPTION, LABEL, NUMBER, Tokens};
use rune::{El, Phase, TextEdit, col, el, row, text, text_input};

/// Canonical scalar input contract shared with every Forge host: keyboard,
/// wheel and pointer gestures resolve through `ScalarControl` conversions so
/// stepping feel, reset semantics and wire representation match the vectors.
type ScalarGesture = rizz_vm::forge::control::Gesture;

fn apply_scalar(draft: &mut Draft, key: &str, gesture: ScalarGesture) -> Result<(), String> {
    ScalarControl::bind(draft, key)
        .ok_or("Missing Forge control")?
        .apply(draft, gesture)?;
    Ok(())
}

fn step_scalar(draft: &mut Draft, key: &str, delta: f64, fine: bool) -> Result<(), String> {
    let control = ScalarControl::bind(draft, key).ok_or("Missing Forge control")?;
    let gesture = control.step_gesture(delta, fine);
    control.apply(draft, gesture)?;
    Ok(())
}

/// Escape-in-entry for the root key chain: an open exact-entry box is the
/// innermost transient, so Escape cancels it rather than the page or draft.
pub(crate) fn cancel_entry(s: &mut Studio) -> bool {
    s.forge.controls.entry.take().is_some()
}

#[derive(Default)]
pub(super) struct State {
    pub(super) wheel: Option<super::cohesive::PendingWheel>,
    pub(super) group: usize,
    // The roving keyboard stop is also the resize anchor, not the page start.
    pub(super) anchor: usize,
    /// Exact numeric entry for one descriptor, typed straight at the knob.
    /// The descriptor key is stable across paging, unlike the tile index.
    pub(crate) entry: Option<(&'static str, rune::TextEdit)>,
    /// Live scalar drag transaction: begun at pointer down, fed cumulative
    /// logical-point travel as canonical `SetPosition` writes, committed at
    /// release or cancelled with exact baseline restoration. Shared with the
    /// playable surface: one pointer drag is live at a time across views.
    pub(super) transaction: Option<ScalarTransaction>,
    /// Live envelope direct-manipulation gesture in the cohesive ADSR
    /// section: one shared `EnvelopeDrag` at a time, committed or cancelled
    /// with exact baseline restoration like the scalar transaction.
    pub(super) env_drag: Option<rizz_vm::forge::envelope::EnvelopeDrag>,
    /// Live filter-response direct-manipulation gesture, same transaction
    /// discipline as the envelope drag.
    pub(super) filter_drag: Option<rizz_vm::forge::filter::FilterDrag>,
}

impl State {
    pub(super) fn entry_for(&self, key: &str) -> Option<&TextEdit> {
        self.entry
            .as_ref()
            .filter(|(open, _)| *open == key)
            .map(|(_, edit)| edit)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Cursor {
    pub(super) section: usize,
    pub(super) index: usize,
    pub(super) selected: bool,
    /// Some Voice lanes are inspectable and keyboard-reachable but cannot
    /// mutate their latent patch state through any input path.
    pub(super) active: bool,
}

impl Cursor {
    pub(super) fn move_by(self, s: &mut Studio, tx: &mut rune::Tx, delta: isize) {
        let state = &mut s.forge.controls;
        if state.group != self.section {
            return;
        }
        let items = ordered_items(self.section);
        if items.is_empty() {
            return;
        }
        state.anchor = (self.index as isize + delta).rem_euclid(items.len() as isize) as usize;
        let key = format!("forge-deep-{}", items[state.anchor].key);
        dock::focus(s, tx, key);
    }
}

/// Visual section titles are the canonical concise labels; ordering and
/// membership can never drift from the shared deep-editor contract.
fn group_title(section: usize) -> &'static str {
    ControlSection::ALL[section].title()
}
const GROUP_COUNT: usize = ControlSection::ALL.len();

/// Section membership resolves through the canonical table so deep-editor
/// grouping can never drift from the shared contract; layout stays host-owned.
fn group(key: &str) -> Option<usize> {
    control_section(key).map(|section| section as usize)
}

/// Keyboard-stop ordering for one section. Cohesive sections order stops by
/// the shared focus order, which is not always catalog order: the filter
/// response lanes are cutoff, resonance, mode, cascade, negative, with the
/// non-response lanes (drive, vowel) following. The roving anchor indexes
/// into this ordering so Page Up/Down walks the canonical sequence.
pub(super) fn ordered_items(section: usize) -> Vec<&'static Descriptor> {
    let items: Vec<_> = DESCRIPTORS
        .iter()
        .filter(|d| group(d.key) == Some(section))
        .collect();
    let suffixes: &[&str] = match section {
        // Voice cohesive order: mode, polyphony, routing, glide time, glide
        // trigger, then glide type. Catalog order leads with glide time,
        // which is focus stop 4 in the shared contract.
        0 => &[
            "mode",
            "polyphony",
            "routing",
            "glide.time",
            "glide.trigger",
            "glide.type",
        ],
        3 | 4 => &[
            ".cutoff",
            ".resonance",
            ".mode",
            ".cascade",
            ".negative",
            ".drive",
            ".vowel",
        ],
        // Oscillator cohesive order: table, warp mode, position, level, warp
        // amount, then the tuning lanes. Position/level sit early in catalog
        // order but are focus stops 3 and 4 in the shared contract.
        1 | 2 => &[
            ".table",
            ".warp.mode",
            ".pos",
            ".level",
            ".warp.amount",
            ".unison",
            ".detune",
            ".curve",
            ".spread",
            ".blend",
            ".random",
        ],
        // LFO cohesive order: shape, division, origin, global, bipolar, then
        // free rate, fine, phase, delay, fade, width, step count.
        8..=11 => &[
            ".shape", ".sync", ".origin", ".global", ".bipolar", ".rate", ".fine", ".phase",
            ".delay", ".fade", ".width", ".count",
        ],
        _ => return items,
    };
    let mut out: Vec<&'static Descriptor> = Vec::with_capacity(items.len());
    for suffix in suffixes {
        if let Some(d) = items.iter().copied().find(|d| d.key.ends_with(suffix)) {
            out.push(d);
        }
    }
    for d in items {
        if !out.iter().any(|o| o.key == d.key) {
            out.push(d);
        }
    }
    out
}

/// Both direct focus and the dock's roving stop open the same inline
/// editor. Enter starts empty; a printable character seeds the field.
fn begin_entry(s: &mut Studio, tx: &mut rune::Tx, key: &'static str, seed: &str) {
    if s.forge.controls.entry.is_some() {
        return;
    }
    let mut edit = TextEdit::default();
    edit.replace_text(seed);
    s.forge.controls.entry = Some((key, edit));
    tx.instant();
}

fn knob(
    t: Tokens,
    target: Target,
    d: &'static Descriptor,
    (x, label, modulated): (f64, &str, &str),
    size: f32,
    cursor: Option<Cursor>,
    dock: &Dock,
) -> El {
    let colors = fx::PedalColors {
        enclosure: t.raised,
        edge: t.stroke,
        accent: t.accent,
        ink: t.text,
        metal: t.secondary,
    };
    let key = format!("forge-deep-{}", d.key);
    let arrows = if dock.enabled() {
        "Left/Right selects an item. Up/Down"
    } else {
        "Arrows"
    };
    let face = fx::knob_face(size, x as f32, colors, cursor.is_some(), None)
        .key(key.clone())
        .role("slider")
        .label(d.key)
        .range_value(x, 0., 1.)
        .a11y_value(label.to_owned())
        .help(format!(
            "{} Page Up/Down selects a control. {arrows} or wheel step; Delete or double-click resets.{mod_help}",
            d.help,
            mod_help = if modulated.is_empty() {
                String::new()
            } else {
                format!(" Modulated by {modulated}.")
            }
        ));
    let Some(cursor) = cursor else {
        return face.disabled(true);
    };
    let apply_one = move |s: &mut Studio, gesture: ScalarGesture| {
        super::edit(s, target, move |draft| apply_scalar(draft, d.key, gesture));
    };
    let step_one = move |s: &mut Studio, delta: f64, fine: bool| {
        super::edit(s, target, move |draft| {
            step_scalar(draft, d.key, delta, fine)
        });
    };
    let face = face
        .focus_ring(2., 1., t.text)
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            match ev.key {
                rune::Key::PageUp => cursor.move_by(s, tx, -1),
                rune::Key::PageDown => cursor.move_by(s, tx, 1),
                // Keep inspection navigation, but never open an entry or
                // change a disabled lane.
                _ if !cursor.active => return false,
                rune::Key::Delete => apply_one(s, ScalarGesture::Reset),
                // Shift+arrows are the fine-stepping chord: coarse arrows reach
                // the knob through the focus step handler, so only the fine
                // variant is intercepted here. Continuous controls scale by
                // the canonical FINE_STEP_RATIO; discrete still move one item.
                rune::Key::Up if ev.mods.shift => step_one(s, 1., true),
                rune::Key::Down if ev.mods.shift => step_one(s, -1., true),
                rune::Key::Enter => begin_entry(s, tx, d.key, ""),
                rune::Key::Text(ref typed)
                    if typed.chars().count() == 1 && !typed.contains(char::is_control) =>
                {
                    begin_entry(s, tx, d.key, typed);
                }
                _ => return false,
            }
            true
        })
        .on_step(move |s: &mut Studio, delta, _| {
            if cursor.active {
                step_one(s, delta as f64, false);
            }
        })
        .on_step_limit(move |s: &mut Studio, end, _| {
            if cursor.active {
                apply_one(s, ScalarGesture::SetPosition(if end { 1. } else { 0. }));
            }
        })
        .on_set_value(move |s: &mut Studio, v, _| {
            if cursor.active && v.is_finite() {
                apply_one(s, ScalarGesture::SetPosition(v));
            }
        })
        .on_double_press(move |s: &mut Studio, tx: &mut rune::Tx| {
            cursor.move_by(s, tx, 0);
            if cursor.active {
                apply_one(s, ScalarGesture::Reset);
            }
        })
        .on_wheel(move |s: &mut Studio, wheel, tx| {
            if !cursor.active {
                return false;
            }
            if wheel.cancelled || wheel.momentum || wheel.mods.cmd || wheel.mods.alt {
                return true;
            }
            let ticks = -wheel
                .ticks
                .unwrap_or_else(|| wheel.unrouted_dy.unwrap_or(wheel.dy) / 40.);
            if !ticks.is_finite() || ticks == 0. {
                return false;
            }
            // Wheel input need not start with a pointer down. Keep subsequent
            // keyboard edits and the reflow anchor on the knob just edited.
            cursor.move_by(s, tx, 0);
            step_one(s, f64::from(ticks), wheel.mods.shift);
            true
        })
        .on_drag(move |s: &mut Studio, drag, tx| {
            if !cursor.active {
                if drag.phase == Phase::Down {
                    cursor.move_by(s, tx, 0);
                }
                return;
            }
            match drag.phase {
                Phase::Down => {
                    // A scalar drag is one canonical transaction: the baseline
                    // captured here stays the stable origin for every
                    // cumulative travel write until commit or cancellation.
                    s.forge.controls.transaction = s
                        .forge
                        .editor
                        .as_ref()
                        .filter(|e| e.writable(s, target))
                        .and_then(|e| ScalarTransaction::begin(&e.draft, d.key));
                    cursor.move_by(s, tx, 0);
                }
                Phase::Move => {
                    // Rune delivers travel in logical window points already, so
                    // no host scale conversion applies here; non-finite travel
                    // is rejected by the canonical conversion itself.
                    let Some(delta) =
                        knob_position_delta(drag.dx, drag.dy, drag.press_mods().shift)
                    else {
                        return;
                    };
                    if delta == 0. {
                        return;
                    }
                    let Some(mut transaction) = s.forge.controls.transaction.take() else {
                        return;
                    };
                    let position = transaction.baseline_normalized() + delta;
                    let mut stale = false;
                    super::edit(s, target, |draft| {
                        match transaction.change(draft, ScalarGesture::SetPosition(position)) {
                            Ok(_) => Ok(()),
                            Err(e) => {
                                stale = true;
                                Err(e)
                            }
                        }
                    });
                    // A stale transaction must not keep overwriting a newer
                    // draft: drop it and let the validation notice surface.
                    if !stale {
                        s.forge.controls.transaction = Some(transaction);
                    }
                }
                Phase::Up => {
                    if let Some(transaction) = s.forge.controls.transaction.take() {
                        let cancelled = drag.cancelled();
                        super::edit(s, target, move |draft| {
                            if cancelled {
                                transaction.cancel(draft).map(|_| ())
                            } else {
                                transaction.commit(draft).map(|_| ())
                            }
                        });
                        tx.instant();
                    }
                }
            }
        })
        .focusable(cursor.selected);
    dock.on_select(&key, move |s| {
        let state = &mut s.forge.controls;
        if state.group == cursor.section {
            state.anchor = cursor.index;
        }
    });
    dock.bind(face, key, move |s, gesture, tx| match gesture {
        Gesture::Press if cursor.active => begin_entry(s, tx, d.key, ""),
        Gesture::Step(delta) if cursor.active => step_one(s, f64::from(delta), false),
        Gesture::Reset if cursor.active => apply_one(s, ScalarGesture::Reset),
        Gesture::Page(delta) => cursor.move_by(s, tx, delta),
        _ => (),
    })
}

/// Display caption for contexts the shared contract does not cover: the
/// section header already carries the group identity, so the prefix is
/// redundant — `osc1.warp.amount` reads "Warp amount". Sentence case with
/// separators as spaces, matching the contract caption style.
pub(super) fn concise_caption(key: &str) -> String {
    let suffix = key.split_once('.').map(|(_, rest)| rest).unwrap_or(key);
    let mut out = String::with_capacity(suffix.len());
    for (i, word) in suffix.replace('.', " ").split('_').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let mut chars = word.chars();
        match chars.next() {
            Some(first) if out.is_empty() => out.extend(first.to_uppercase().chain(chars)),
            Some(first) => out.extend([first].into_iter().chain(chars)),
            None => (),
        }
    }
    out
}

pub(super) fn tile(
    draft: &Draft,
    d: &'static Descriptor,
    caption: &str,
    t: Tokens,
    (w, h): (f32, f32),
    cursor: Option<Cursor>,
    (state, dock): (&State, &Dock),
) -> El {
    let target = draft.target();
    let value = draft.value(d.key).unwrap_or_default();
    let x = position(d, &value);
    // A tile that can open an editor must also mount it. Bind by stable
    // descriptor key here rather than relying on each section to pass the
    // right field when lanes wrap, move or become inactive.
    let cursor = cursor.filter(|_| x.is_some());
    let entry = state
        .entry_for(d.key)
        .filter(|_| cursor.is_some_and(|c| c.active));
    let label = readout(d, &value);
    let size = (h - 38.).clamp(28., 70.);
    // Destination feedback: routes naming this parameter mark the tile, so a
    // musician sees what is modulated without opening the Matrix page.
    let mut sources: Vec<&str> = draft
        .routes()
        .iter()
        .filter(|r| r["dest"].as_str() == Some(d.key))
        .filter_map(|r| r["source"].as_str())
        .collect();
    sources.sort_unstable();
    sources.dedup();
    let modulated = sources.join(", ");
    let caption = row()
        .center_y()
        .gap(3.)
        .child(text(caption).font(CAPTION).color(t.secondary).max_lines(1));
    let caption = if sources.is_empty() {
        caption
    } else {
        caption.child(
            el().size(5., 5.)
                .fill(t.accent)
                .radius(2.5)
                .key(format!("forge-mod-{}", d.key))
                .label(format!("{} is modulated by {}", d.key, modulated)),
        )
    };
    col()
        .size(w, h)
        .items_center()
        .justify_center()
        .gap(2.)
        .fill(t.raised)
        .radius(t.control_radius)
        .child(caption)
        .child(knob(
            t,
            target,
            d,
            (x.unwrap_or_default(), &label, &modulated),
            size,
            cursor,
            dock,
        ))
        .child(if let Some(edit) = entry {
            text_input(edit, rune::TextStyle::new(11., 500.))
                .key(format!("forge-entry-{}", d.key))
                .on_mount(move |_: &mut Studio, tx| {
                    // The element only exists from this frame on; focusing it
                    // here is the production idiom (arrangement does the same).
                    let key = format!("forge-entry-{}", d.key);
                    tx.focus(&key, false);
                    tx.scroll_into_view(key);
                })
                .label(format!("Exact value for {}", d.key))
                .help("Type a value with units, Enter commits, Escape cancels.")
                .single_line()
                // Readout-width, not tile-width: a full-width strip reads as a
                // glitch against the small knob readout it replaces.
                .size((w - 12.).clamp(48., 96.), 20.)
                .padding(4.)
                .color(t.text)
                .fill(t.background)
                .radius(4.)
                .focus_ring(1., 1., t.accent)
                .on_edit_opt(move |s: &mut Studio| {
                    s.forge
                        .controls
                        .entry
                        .as_mut()
                        .filter(|(key, _)| *key == d.key)
                        .map(|(_, edit)| edit)
                })
                .on_focus_change(move |s: &mut Studio, focused, tx| {
                    // Tab, clicking elsewhere, or unmounting a lane must not
                    // leave an invisible edit blocking the next exact entry.
                    if !focused && s.forge.controls.entry_for(d.key).is_some() {
                        s.forge.controls.entry = None;
                        tx.instant();
                    }
                })
                .on_key_preview(move |s: &mut Studio, ev, tx| {
                    if ev.key == rune::Key::Escape && s.forge.controls.entry_for(d.key).is_some() {
                        s.forge.controls.entry = None;
                        dock::focus(s, tx, format!("forge-deep-{}", d.key));
                        true
                    } else {
                        false
                    }
                })
                .on_submit(move |s: &mut Studio, tx| {
                    let Some(edit) = s.forge.controls.entry_for(d.key) else {
                        return;
                    };
                    let typed = edit.text.clone();
                    super::edit(s, target, move |draft| {
                        let value = parse(d, &typed)?;
                        draft.set(d.key, value)
                    });
                    if s.notice.is_empty() {
                        s.forge.controls.entry = None;
                        dock::focus(s, tx, format!("forge-deep-{}", d.key));
                    } else {
                        // Preserve the same edit (selection, caret and undo)
                        // on a rejected parse so the musician can retry.
                        tx.focus(format!("forge-entry-{}", d.key), false);
                        tx.instant();
                    }
                })
        } else {
            text(label)
                .font(NUMBER)
                .color(t.text)
                .max_lines(1)
                .key(format!("forge-readout-{}", d.key))
        })
}

fn group_nav_row(
    prev_group: El,
    next_group: El,
    prev_page: El,
    next_page: El,
    w: f32,
    title: &str,
    t: Tokens,
) -> El {
    row()
        .center_y()
        .gap(4.)
        .child(prev_group)
        .child(next_group)
        .child(
            el().w(w - 268.)
                .center()
                .child(text(title).font(LABEL).color(t.accent)),
        )
        .child(prev_page)
        .child(next_page)
}

/// Group navigation for the cohesive sections: group stepping stays, paging
/// does not exist because every control of the section is visible.
pub(super) fn group_nav(s: &Studio, t: Tokens, w: f32, enabled: bool, dock: &Dock) -> El {
    let section = s.forge.controls.group;
    let group_button = |forward: bool| {
        let (key, label) = if forward {
            ("next", "Group ›")
        } else {
            ("prev", "‹ Group")
        };
        let key = format!("forge-deep-{key}-group");
        let face = fx::button(t, key.clone(), label, 68., false, enabled, |_| {});
        if !enabled {
            return face;
        }
        dock.button(face, key, move |s, _| {
            let state = &mut s.forge.controls;
            let delta = if forward { 1 } else { GROUP_COUNT - 1 };
            state.group = (state.group + delta) % GROUP_COUNT;
            state.anchor = 0;
        })
    };
    let spacer = |key: &str| el().w(58.).key(format!("forge-deep-nav-spacer-{key}"));
    group_nav_row(
        group_button(false),
        group_button(true),
        spacer("a"),
        spacer("b"),
        w,
        group_title(section),
        t,
    )
}

pub(super) fn view(
    s: &Studio,
    draft: &Draft,
    viz: &super::viz::Cache,
    t: Tokens,
    (w, h): (f32, f32),
    enabled: bool,
    dock: &Dock,
) -> El {
    let state = &s.forge.controls;
    let section = state.group;
    // The voice group renders as the cohesive shared section: canonical
    // mode/routing/glide lanes with modulated zero-base eligibility. The
    // generic paged grid below remains for every other section.
    if super::vsection::voice_section(section) {
        let nav_height = 28. + 6.;
        let mut body = col()
            .size(w, nav_height + super::vsection::required_height(w))
            .gap(6.);
        body = body.child(group_nav(s, t, w, enabled, dock));
        return body.child(super::vsection::view(s, draft, t, w, enabled, dock));
    }
    // Envelope groups render as the cohesive shared ADSR section: canonical
    // layout, DSP preview with direct manipulation, and the retrigger lane.
    // The generic paged grid below remains for every other section.
    if let Some(n) = super::adsr::envelope_number(section) {
        let nav_height = 28. + 6.;
        let mut body = col()
            .size(w, nav_height + super::adsr::required_height(s, draft, n, w))
            .gap(6.);
        body = body.child(group_nav(s, t, w, enabled, dock));
        return body.child(super::adsr::view(s, draft, n, t, w, enabled, dock));
    }
    if let Some(n) = super::osection::oscillator_number(section) {
        let nav_height = 28. + 6.;
        let mut body = col()
            .size(w, nav_height + super::osection::required_height(w))
            .gap(6.);
        body = body.child(group_nav(s, t, w, enabled, dock));
        return body.child(super::osection::view(s, draft, n, t, w, enabled, dock));
    }
    if super::macstrip::macro_section(section) {
        let nav_height = 28. + 6.;
        let mut body = col()
            .size(w, nav_height + super::macstrip::required_height(w))
            .gap(6.);
        body = body.child(group_nav(s, t, w, enabled, dock));
        return body.child(super::macstrip::view(s, draft, t, w, enabled, dock));
    }
    if let Some(n) = super::lfosection::lfo_number(section) {
        let nav_height = 28. + 6.;
        let mut body = col()
            .size(w, nav_height + super::lfosection::required_height(w))
            .gap(6.);
        body = body.child(group_nav(s, t, w, enabled, dock));
        return body.child(super::lfosection::view(s, draft, n, t, w, enabled, dock));
    }
    if let Some(n) = super::fresponse::filter_number(section) {
        let nav_height = 28. + 6.;
        let mut body = col()
            .size(w, nav_height + super::fresponse::required_height(w))
            .gap(6.);
        body = body.child(group_nav(s, t, w, enabled, dock));
        return body.child(super::fresponse::view(s, draft, n, t, w, enabled, dock));
    }
    let items = ordered_items(section);
    let columns = ((w / 174.) as usize).clamp(2, 4);
    // Live canonical analysis for the group being edited — the oscillator
    // shape, filter response, envelope or LFO the knobs below describe.
    // Short layouts keep the knobs; the strip yields first.
    let group_key = super::viz::viz_group(section).filter(|_| h >= 236.);
    let viz_h = if group_key.is_some() { 76. } else { 0. };
    let strip = group_key.and_then(|g| super::viz::strip(viz, draft, g, t, w, 56.));
    let grid_h = h - viz_h;
    let rows = if grid_h >= 190. { 2 } else { 1 };
    let count = rows * columns;
    let pages = items.len().div_ceil(count).max(1);
    let page = (state.anchor / count).min(pages - 1);
    let group_button = |forward: bool| {
        let (key, label) = if forward {
            ("next", "Group ›")
        } else {
            ("prev", "‹ Group")
        };
        let key = format!("forge-deep-{key}-group");
        let face = fx::button(t, key.clone(), label, 68., false, enabled, |_| {});
        if !enabled {
            return face;
        }
        dock.button(face, key, move |s, _| {
            let state = &mut s.forge.controls;
            let delta = if forward { 1 } else { GROUP_COUNT - 1 };
            state.group = (state.group + delta) % GROUP_COUNT;
            state.anchor = 0;
        })
    };
    let page_button = |forward: bool| {
        let (key, label) = if forward {
            ("next", "Page ›")
        } else {
            ("prev", "‹ Page")
        };
        let key = format!("forge-deep-{key}-page");
        let enabled = enabled && pages > 1;
        let face = fx::button(t, key.clone(), label, 58., false, enabled, |_| {});
        if !enabled {
            return face;
        }
        dock.button(face, key, move |s, _| {
            let state = &mut s.forge.controls;
            if state.group == section {
                let delta = if forward { 1 } else { pages - 1 };
                state.anchor = ((state.anchor / count + delta) % pages) * count;
            }
        })
    };
    let nav = group_nav_row(
        group_button(false),
        group_button(true),
        page_button(false),
        page_button(true),
        w,
        &format!("{} · {}/{}", group_title(section), page + 1, pages),
        t,
    );
    let mut body = col().size(w, h).gap(6.).child(nav);
    if let Some(strip) = strip {
        body = body.child(strip);
    }
    let width = (w - 6. * (columns - 1) as f32) / columns as f32;
    let height = (grid_h - 36. - 6. * (rows - 1) as f32) / rows as f32;
    let start = page * count;
    for (row_index, line) in items[start..(start + count).min(items.len())]
        .chunks(columns)
        .enumerate()
    {
        let mut strip = row().key(format!("forge-row-{row_index}")).gap(6.);
        for (column, d) in line.iter().enumerate() {
            let index = start + row_index * columns + column;
            let cursor = enabled.then_some(Cursor {
                section,
                index,
                selected: index == state.anchor,
                active: true,
            });
            strip = strip.child(
                tile(
                    draft,
                    d,
                    &concise_caption(d.key),
                    t,
                    (width, height),
                    cursor,
                    (state, dock),
                )
                .key(format!("forge-tile-{}", d.key)),
            );
        }
        body = body.child(strip);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{DeviceId, TrackId};
    use serde_json::json;

    #[test]
    fn deep_groups_cover_every_scalar_except_matrix_depths() {
        let mut counts = [0; GROUP_COUNT];
        for d in &DESCRIPTORS {
            if let Some(g) = group(d.key) {
                assert!(!d.key.starts_with("matrix."));
                counts[g] += 1;
            } else {
                assert!(d.key.starts_with("matrix."));
            }
        }
        assert_eq!(
            counts,
            [6, 11, 11, 7, 7, 8, 8, 8, 12, 12, 12, 12, 64, 64, 64, 64, 8]
        );
    }

    #[test]
    fn deep_steps_keep_forge_wire_types_and_reject_invalid_combinations() {
        let target = Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        };
        let mut draft = Draft::new(target, json!({"version":1,"set":{}})).unwrap();
        // Coarse integer step, choice/continuous positioning and boolean step
        // all resolve through the canonical ScalarControl conversion.
        for (key, gesture, expected) in [
            ("osc1.unison", ScalarGesture::Step(1.), json!(2)),
            (
                "osc2.table",
                ScalarGesture::SetPosition(1.),
                json!("White Rapids"),
            ),
            ("filter1.cascade", ScalarGesture::Step(1.), json!(true)),
            (
                "filter2.cutoff",
                ScalarGesture::SetPosition(0.5),
                json!(0.5),
            ),
            (
                "lfo4.step.32.value",
                ScalarGesture::SetPosition(0.),
                json!(0.),
            ),
        ] {
            apply_scalar(&mut draft, key, gesture).unwrap();
            assert_eq!(draft.value(key), Some(expected));
        }
        step_scalar(&mut draft, "lfo1.sync", -100., false).unwrap();
        assert_eq!(draft.value("lfo1.sync"), Some(json!("free")));
        apply_scalar(&mut draft, "lfo1.sync", ScalarGesture::Reset).unwrap();
        assert_eq!(draft.value("lfo1.sync"), Some(json!("1/4")));
        assert!(apply_scalar(&mut draft, "lfo1.origin", ScalarGesture::SetPosition(1.)).is_err());
        assert_eq!(draft.value("lfo1.origin"), Some(json!("transport")));
        assert_eq!(draft.target(), target);
    }

    #[test]
    fn concise_caption_drops_the_section_prefix() {
        // The section header carries group identity, so tile captions drop
        // the redundant prefix and read in contract sentence case.
        assert_eq!(concise_caption("osc1.warp.amount"), "Warp amount");
        assert_eq!(concise_caption("env1.attack_curve"), "Attack curve");
        assert_eq!(concise_caption("filter1.drive"), "Drive");
        assert_eq!(concise_caption("lfo1.rate"), "Rate");
        assert!(
            concise_caption("osc1.warp.amount").len() < "osc1.warp.amount".len(),
            "the concise form must be narrower than the raw key"
        );
    }
}
