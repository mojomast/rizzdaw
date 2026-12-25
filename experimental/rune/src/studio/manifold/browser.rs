//! U22 unified Forge/Strings/Granular browser: one catalog surface spanning
//! the three device families. Every record is host-supplied (factory and
//! user alike); search text and filters are musician state; favorites are
//! displayed host truth — toggling emits an intent and the star changes only
//! when the host re-supplies the catalog. Committing a selection is always
//! an explicit create-versus-replace choice with declared MIDI ownership,
//! and replacing a target with unsaved edits gates behind an explicit dirty
//! confirmation. The browser itself instantiates nothing.

use rune::tok::space::{S1, S2, S3, S6};
use rune::{Cx, El, Key, col, row, spacer, text, text_input};
use rizzdaw_rune::design::{CAPTION, LABEL, SECTION, Tokens};

use super::state::{
    Action, BrowserTarget, DeviceFamily, EntryOrigin, InstanceId, MidiOwnership, State,
    instance_has_unsaved_edits,
};
use super::{Host, dispatch};

/// Browser view. Renders nothing when closed so callers can compose it
/// unconditionally.
pub fn view<S: Host + 'static>(s: &S, cx: &mut Cx<S>, t: Tokens) -> El {
    let _ = cx;
    let state = s.manifold();
    if !state.browser.open {
        return col().key("manifold-browser-closed");
    }
    let browser = &state.browser;
    let visible = browser.visible();

    let mut root = col()
        .key("manifold-browser")
        .role("dialog")
        .label("Instrument browser")
        .gap(S3)
        .padding(S6)
        .fill(t.panel)
        .border(1.0, t.stroke)
        .radius(8.0);

    // Header.
    root = root.child(
        row()
            .center_y()
            .child(text("Instrument browser").font(SECTION).color(t.text))
            .child(spacer())
            .child(
                button::<S>(t, "manifold-browser-close", "Close").on_press(|s: &mut S| {
                    dispatch(s, Action::CloseBrowser);
                }),
            ),
    );

    // Family filter: All plus the three families, exactly one active.
    let mut families = row()
        .key("manifold-browser-families")
        .role("group")
        .label("Device family filter")
        .center_y()
        .gap(S1);
    families = families.child(filter_chip::<S>(
        t,
        "manifold-browser-family-all",
        "All",
        browser.family.is_none(),
    ));
    for family in DeviceFamily::ALL {
        families = families.child(filter_chip::<S>(
            t,
            &format!("manifold-browser-family-{}", family.name()),
            family.name(),
            browser.family == Some(family),
        ));
    }
    root = root.child(families);

    // Search + favorites filter, composing exactly like the preset list.
    let search = text_input(&browser.search, CAPTION)
        .key("manifold-browser-search")
        .label("Search instruments")
        .single_line()
        .max_len(64)
        .h(26.0)
        .grow(1.0)
        .padding(5.0)
        .fill(t.background)
        .border(1.0, t.stroke)
        .radius(4.0)
        .color(t.text)
        .caret_color(t.accent)
        .placeholder("Search instruments…", t.secondary)
        .on_edit(move |s: &mut S| &mut s.manifold_mut().browser.search)
        .on_input_change(|s: &mut S, _tx| {
            s.manifold_mut().browser.cursor = 0;
        })
        .on_input_key(move |s: &mut S, event, _tx| match event.key {
            Key::Down => {
                dispatch(s, Action::BrowserMoveCursor(1));
                true
            }
            Key::Up => {
                dispatch(s, Action::BrowserMoveCursor(-1));
                true
            }
            Key::Enter => {
                dispatch(s, Action::BrowserChooseHighlighted);
                true
            }
            _ => false,
        });
    let fav_active = browser.favorites_only;
    let fav_toggle = {
        let face = row()
            .key("manifold-browser-favorites-only")
            .role("button")
            .label(if fav_active {
                "Show all instruments"
            } else {
                "Show favorites only"
            })
            .center()
            .h(26.0)
            .px(S2)
            .radius(4.0)
            .border(1.0, if fav_active { t.accent } else { t.stroke })
            .fill(if fav_active { t.raised } else { t.panel })
            .child(
                text(if fav_active { "★ Favorites" } else { "☆ All" })
                    .font(CAPTION)
                    .color(if fav_active { t.accent } else { t.secondary }),
            );
        t.interactive(face)
            .press_on_return()
            .checked(fav_active)
            .help("Restrict the list to favorite instruments")
            .on_press(|s: &mut S| dispatch(s, Action::BrowserToggleFavoritesOnly))
    };
    root = root.child(row().center_y().gap(S1).child(search).child(fav_toggle));

    // Entry list.
    let mut list = col()
        .key("manifold-browser-entries")
        .role("listbox")
        .label("Instruments")
        .gap(S1);
    if visible.is_empty() {
        let caption = if browser.entries.is_empty() {
            "The host has not supplied any instruments."
        } else {
            "No instruments match."
        };
        list = list.child(text(caption).font(CAPTION).color(t.secondary).px(S1).py(S1));
    }
    for (position, (real, entry)) in visible.iter().enumerate() {
        let real = *real;
        let selected = browser.selected == Some(real);
        let highlighted = position == browser.cursor;
        let name = entry.name.clone();
        let family = entry.family.name();
        let origin = entry.origin.name();
        let starred = entry.favorite;
        let mut face = row()
            .key(format!("manifold-browser-entry-{real}"))
            .role("option")
            .label(format!(
                "{name}, {family}, {origin}{}",
                if starred { ", favorite" } else { "" },
            ))
            .center_y()
            .gap(S2)
            .padding(S2)
            .fill(if selected || highlighted { t.raised } else { t.panel })
            .border(
                1.0,
                if selected || highlighted { t.accent } else { t.stroke },
            )
            .radius(6.0)
            .child(
                text(if starred { "★" } else { "☆" })
                    .font(LABEL)
                    .color(if starred { t.accent } else { t.secondary }),
            )
            .child(text(name).font(LABEL).color(t.text).grow(1.0))
            .child(badge(t, family, t.secondary))
            .child(badge(
                t,
                origin,
                if entry.origin == EntryOrigin::User {
                    t.accent
                } else {
                    t.secondary
                },
            ));
        if selected {
            face = face.child(badge(t, "Selected", t.accent));
        }
        let rowface = t
            .interactive(face)
            .focus_selected(selected)
            .on_press(move |s: &mut S| dispatch(s, Action::BrowserSelectEntry(real)));
        let star_label: &'static str = if starred { "Unstar" } else { "Star" };
        let star = {
            let face = row()
                .key(format!("manifold-browser-star-{real}"))
                .role("button")
                .label(star_label)
                .center()
                .h(24.0)
                .px(S2)
                .radius(4.0)
                .border(1.0, t.stroke)
                .fill(t.panel)
                .child(text(star_label).font(CAPTION).color(t.secondary));
            t.interactive(face)
                .press_on_return()
                .help("Ask the host to change this favorite marking")
                .on_press(move |s: &mut S| dispatch(s, Action::BrowserToggleFavorite(real)))
        };
        list = list.child(
            row()
                .key(format!("manifold-browser-row-{real}"))
                .center_y()
                .gap(S1)
                .child(rowface.grow(1.0))
                .child(star),
        );
    }
    root = root.child(list);

    // Explicit create-versus-replace target: both paths visible with their
    // exact MIDI consequence, never an implicit default.
    let mut target = col()
        .key("manifold-browser-target")
        .role("radiogroup")
        .label("What should happen")
        .gap(S1);
    let create_selected = browser.target == BrowserTarget::CreateNew;
    target = target.child(
        target_row::<S>(
            t,
            "manifold-browser-target-create",
            "Create a new instrument",
            MidiOwnership::FreshLane.describe(),
            create_selected,
        )
        .on_press(|s: &mut S| dispatch(s, Action::BrowserTargetCreate)),
    );
    for instance in state.instances.iter() {
        let id = instance.id;
        let chosen = browser.target == BrowserTarget::Replace(id);
        let dirty = instance_has_unsaved_edits(state, id);
        target = target.child(
            target_row::<S>(
                t,
                &format!("manifold-browser-target-replace-{}", id.0),
                &format!("Replace {}", instance.name),
                &format!(
                    "{}{}",
                    MidiOwnership::RetainedByTarget.describe(),
                    if dirty {
                        "; this instrument has unsaved edits"
                    } else {
                        ""
                    },
                ),
                chosen,
            )
            .on_press(move |s: &mut S| dispatch(s, Action::BrowserTargetReplace(id))),
        );
    }
    root = root.child(target);

    // Dirty confirmation interstitial: the only way a replacement over
    // unsaved edits proceeds.
    if browser.dirty_armed {
        let mut warning = col()
            .key("manifold-browser-dirty-gate")
            .role("alert")
            .label("Unsaved edits will be discarded")
            .gap(S2)
            .padding(S3)
            .fill(t.raised)
            .border(1.0, t.warning)
            .radius(6.0)
            .child(
                text("Replacing this instrument discards its unsaved edits.")
                    .font(LABEL)
                    .color(t.warning)
                    .wrap(),
            )
            .child(
                text("The lane's recorded notes are kept either way.")
                    .font(CAPTION)
                    .color(t.secondary)
                    .wrap(),
            );
        warning = warning.child(
            row().center_y().gap(S2).child(
                button::<S>(t, "manifold-browser-dirty-discard", "Discard edits and replace")
                    .on_press(|s: &mut S| dispatch(s, Action::BrowserConfirmDirty)),
            )
            .child(
                button::<S>(t, "manifold-browser-dirty-keep", "Keep edits")
                    .on_press(|s: &mut S| dispatch(s, Action::BrowserCancelDirty)),
            ),
        );
        root = root.child(warning);
    }

    // Footer: the confirm button names exactly what will happen.
    let confirm_label = confirm_caption(state);
    let confirm_enabled = browser.selected.is_some() && !visible.is_empty();
    root = root.child(
        row().center_y().gap(S2).child(spacer()).child(
            button::<S>(t, "manifold-browser-confirm", "Confirm")
                .help(&confirm_label)
                .on_press(move |s: &mut S| {
                    if confirm_enabled {
                        dispatch(s, Action::BrowserConfirmSelection);
                    }
                }),
        ),
    );
    root = root.child(
        text(confirm_label)
            .font(CAPTION)
            .color(t.secondary)
            .wrap(),
    );
    root
}

/// The exact caption of what confirming would do — create versus replace is
/// never ambiguous, and the MIDI consequence travels with it.
fn confirm_caption(state: &State) -> String {
    let browser = &state.browser;
    let Some(selected) = browser.selected else {
        return "Choose an instrument first.".to_owned();
    };
    let Some(entry) = browser.entries.get(selected) else {
        return "Choose an instrument first.".to_owned();
    };
    match browser.target {
        BrowserTarget::CreateNew => format!(
            "Create {} — {}",
            entry.name,
            MidiOwnership::FreshLane.describe()
        ),
        BrowserTarget::Replace(id) => {
            let name = state
                .instances
                .iter()
                .find(|i| i.id == id)
                .map(|i| i.name.as_str())
                .unwrap_or("the target");
            format!(
                "Replace {name} with {} — {}",
                entry.name,
                MidiOwnership::RetainedByTarget.describe()
            )
        }
    }
}

fn badge(t: Tokens, label: &str, color: rune::Color) -> El {
    text(label.to_owned())
        .font(CAPTION)
        .color(t.background)
        .px(S1)
        .fill(color)
        .radius(4.0)
}

fn filter_chip<S: Host + 'static>(t: Tokens, key: &str, label: &'static str, active: bool) -> El {
    let family: Option<DeviceFamily> = match label {
        "All" => None,
        "Forge" => Some(DeviceFamily::Forge),
        "Strings" => Some(DeviceFamily::Strings),
        "Granular" => Some(DeviceFamily::Granular),
        _ => None,
    };
    let face = row()
        .key(key.to_owned())
        .role("button")
        .label(format!("Show {label} instruments"))
        .center()
        .h(26.0)
        .px(S2)
        .radius(4.0)
        .border(1.0, if active { t.accent } else { t.stroke })
        .fill(if active { t.raised } else { t.panel })
        .child(
            text(label)
                .font(CAPTION)
                .color(if active { t.accent } else { t.secondary }),
        );
    t.interactive(face)
        .press_on_return()
        .checked(active)
        .on_press(move |s: &mut S| dispatch(s, Action::BrowserFamilyFilter { family }))
}

fn target_row<S: Host + 'static>(
    t: Tokens,
    key: &str,
    title: &str,
    consequence: &str,
    selected: bool,
) -> El {
    let face = col()
        .key(key.to_owned())
        .role("radio")
        .label(format!("{title} — {consequence}"))
        .gap(S1 / 2.0)
        .padding(S2)
        .fill(if selected { t.raised } else { t.panel })
        .border(1.0, if selected { t.accent } else { t.stroke })
        .radius(6.0)
        .child(
            row().center_y().gap(S2).child(
                text(if selected { "●" } else { "○" })
                    .font(LABEL)
                    .color(if selected { t.accent } else { t.secondary }),
            )
            .child(text(title.to_owned()).font(LABEL).color(t.text)),
        )
        .child(
            text(consequence.to_owned())
                .font(CAPTION)
                .color(t.secondary)
                .wrap(),
        );
    t.interactive(face).press_on_return().checked(selected)
}

fn button<S: Host + 'static>(t: Tokens, key: &str, label: &'static str) -> El {
    let face = row()
        .key(key.to_owned())
        .role("button")
        .label(label)
        .center()
        .h(28.0)
        .px(S3)
        .radius(5.0)
        .border(1.0, t.stroke)
        .fill(t.raised)
        .child(text(label).font(LABEL).color(t.text));
    t.interactive(face).press_on_return()
}

/// Whether the browser is open — for host key routing and layout.
#[allow(dead_code)] // host composition surface
pub fn open(state: &State) -> bool {
    state.browser.open
}

// Keep InstanceId referenced for the integration surface documentation.
#[allow(dead_code)]
fn _identity_surface(id: InstanceId) -> InstanceId {
    id
}
