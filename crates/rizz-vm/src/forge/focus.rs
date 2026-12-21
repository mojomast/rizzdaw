//! Host-neutral logical focus traversal policy.
//!
//! The structures in this module describe the canonical order and conditional
//! availability of editor focus stops. Hosts still own native focus objects,
//! key delivery, visual focus chrome, screen-reader bridges and focus theft
//! prevention. Collapsed and disabled entries remain in the logical map so
//! recovery can continue from their original positions instead of restarting
//! arbitrarily at the top of the editor.

use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FocusDirection {
    Forward,
    Backward,
}

/// One logical focus stop. `focus_order` is canonical ordering information,
/// not a platform tab-index or native focus object. Disabled and collapsed
/// stops are inspectable in the map but are not focusable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FocusItem {
    /// Stable host-neutral semantic identity, such as a canonical parameter
    /// key or row/control identity. Never use a native widget handle, pointer,
    /// pixel position or localized label.
    pub id: String,
    pub focus_order: usize,
    pub enabled: bool,
    pub collapsed: bool,
}

impl FocusItem {
    pub fn new(id: impl Into<String>, focus_order: usize) -> Self {
        Self {
            id: id.into(),
            focus_order,
            enabled: true,
            collapsed: false,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }
}

/// One logical section in canonical focus order. Collapsing the section
/// removes all of its items from traversal without erasing their positions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FocusSection {
    /// Stable host-neutral semantic section identity, independent of host
    /// docking, tab objects, pixels and localized titles.
    pub id: String,
    pub focus_order: usize,
    pub collapsed: bool,
    pub items: Vec<FocusItem>,
}

impl FocusSection {
    pub fn new(id: impl Into<String>, focus_order: usize, items: Vec<FocusItem>) -> Self {
        Self {
            id: id.into(),
            focus_order,
            collapsed: false,
            items,
        }
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }
}

#[derive(Clone, Copy, Debug)]
struct FlatFocusItem<'a> {
    position: usize,
    section_id: &'a str,
    id: &'a str,
    focusable: bool,
}

fn flattened_focus_items(sections: &[FocusSection]) -> Result<Vec<FlatFocusItem<'_>>, String> {
    let mut sorted_sections: Vec<_> = sections.iter().collect();
    let mut section_ids = BTreeSet::new();
    let mut section_orders = BTreeSet::new();
    for section in &sorted_sections {
        if section.focus_order == 0 {
            return Err(format!("Focus section {} has zero focus order", section.id));
        }
        if !section_ids.insert(section.id.as_str()) {
            return Err(format!("Duplicate focus section id {}", section.id));
        }
        if !section_orders.insert(section.focus_order) {
            return Err(format!(
                "Duplicate focus section order {}",
                section.focus_order
            ));
        }
    }
    sorted_sections.sort_by_key(|section| section.focus_order);

    let mut flat = Vec::new();
    let mut item_ids = BTreeSet::new();
    for section in sorted_sections {
        let mut sorted_items: Vec<_> = section.items.iter().collect();
        let mut item_orders = BTreeSet::new();
        for item in &sorted_items {
            if item.focus_order == 0 {
                return Err(format!("Focus item {} has zero focus order", item.id));
            }
            if !item_orders.insert(item.focus_order) {
                return Err(format!(
                    "Duplicate focus item order {} in section {}",
                    item.focus_order, section.id
                ));
            }
            if !item_ids.insert(item.id.as_str()) {
                return Err(format!("Duplicate focus item id {}", item.id));
            }
        }
        sorted_items.sort_by_key(|item| item.focus_order);
        for item in sorted_items {
            let position = flat.len();
            flat.push(FlatFocusItem {
                position,
                section_id: &section.id,
                id: &item.id,
                focusable: !section.collapsed && !item.collapsed && item.enabled,
            });
        }
    }
    Ok(flat)
}

/// Canonical focusable stops in forward order after all collapsed and
/// disabled entries are filtered out. This is evidence/order information only;
/// hosts still construct their own native tab chains.
pub fn focusable_order(sections: &[FocusSection]) -> Result<Vec<String>, String> {
    Ok(flattened_focus_items(sections)?
        .into_iter()
        .filter(|item| item.focusable)
        .map(|item| item.id.to_owned())
        .collect())
}

fn first_focusable(flat: &[FlatFocusItem<'_>], direction: FocusDirection) -> Option<String> {
    match direction {
        FocusDirection::Forward => flat.iter().find(|item| item.focusable),
        FocusDirection::Backward => flat.iter().rev().find(|item| item.focusable),
    }
    .map(|item| item.id.to_owned())
}

fn scan_after(
    flat: &[FlatFocusItem<'_>],
    start_position: usize,
    direction: FocusDirection,
) -> Option<String> {
    let len = flat.len();
    if len == 0 {
        return None;
    }
    for step in 1..=len {
        let position = match direction {
            FocusDirection::Forward => (start_position + step) % len,
            FocusDirection::Backward => (start_position + len - (step % len)) % len,
        };
        let item = flat.get(position)?;
        if item.focusable {
            return Some(item.id.to_owned());
        }
    }
    None
}

/// Move logical focus in canonical order. Collapsed sections/items and
/// disabled controls are skipped. If the current stop itself has become
/// unavailable, traversal continues from its original position. Unknown or
/// absent current focus starts at the first/last available stop. Traversal
/// wraps at both ends of the supplied surface.
pub fn traverse_focus(
    sections: &[FocusSection],
    current: Option<&str>,
    direction: FocusDirection,
) -> Result<Option<String>, String> {
    let flat = flattened_focus_items(sections)?;
    let Some(current) = current else {
        return Ok(first_focusable(&flat, direction));
    };
    let Some(item) = flat.iter().find(|item| item.id == current) else {
        return Ok(first_focusable(&flat, direction));
    };
    Ok(scan_after(&flat, item.position, direction))
}

/// Resolve a preferred focus target, keeping it when it is still available
/// and otherwise recovering in `fallback_direction` from its original logical
/// position. Unknown preferences start at the boundary in that direction.
pub fn focus_or_fallback(
    sections: &[FocusSection],
    preferred: Option<&str>,
    fallback_direction: FocusDirection,
) -> Result<Option<String>, String> {
    let flat = flattened_focus_items(sections)?;
    let Some(preferred) = preferred else {
        return Ok(first_focusable(&flat, fallback_direction));
    };
    let Some(item) = flat.iter().find(|item| item.id == preferred) else {
        return Ok(first_focusable(&flat, fallback_direction));
    };
    if item.focusable {
        return Ok(Some(item.id.to_owned()));
    }
    Ok(scan_after(&flat, item.position, fallback_direction))
}

/// Initial focus for a modal surface. Modal authors place the safe default
/// first in canonical order; replacement confirmation therefore keeps cancel
/// before confirm. Traversal in the modal is confined to this supplied map.
pub fn initial_modal_focus(modal_sections: &[FocusSection]) -> Result<Option<String>, String> {
    let flat = flattened_focus_items(modal_sections)?;
    Ok(first_focusable(&flat, FocusDirection::Forward))
}

/// Move focus inside a modal surface. Because only modal sections are in the
/// supplied map, forward and reverse traversal wrap inside the modal and
/// cannot leak into the blocked main editor surface.
pub fn traverse_modal(
    modal_sections: &[FocusSection],
    current: Option<&str>,
    direction: FocusDirection,
) -> Result<Option<String>, String> {
    traverse_focus(modal_sections, current, direction)
}

/// Resolve the focus target after a modal closes. The exact activation target
/// is restored while it remains focusable; if it was disabled or collapsed
/// while the modal was open, focus recovers from that target's original
/// logical position rather than jumping to the top of the editor.
pub fn modal_return_focus(
    main_sections: &[FocusSection],
    activation_focus: Option<&str>,
    fallback_direction: FocusDirection,
) -> Result<Option<String>, String> {
    focus_or_fallback(main_sections, activation_focus, fallback_direction)
}

/// Change logical sections while preserving per-section focus memory supplied
/// by the host. `current_focus` is remembered for `leaving_section` when it
/// belongs to that section. The target section restores its remembered stop
/// when still focusable; otherwise it falls forward from that stop's original
/// position. A collapsed section or a section with no enabled controls yields
/// no content focus, so the host can keep focus on its section navigation
/// chrome rather than inventing a hidden target.
pub fn focus_after_section_change(
    sections: &[FocusSection],
    memory: &mut BTreeMap<String, String>,
    leaving_section: &str,
    current_focus: Option<&str>,
    target_section: &str,
) -> Result<Option<String>, String> {
    let flat = flattened_focus_items(sections)?;
    let target = sections
        .iter()
        .find(|section| section.id == target_section)
        .cloned()
        .ok_or_else(|| format!("Unknown focus section {target_section}"))?;
    if let Some(current_focus) = current_focus
        && let Some(item) = flat.iter().find(|item| item.id == current_focus)
        && item.section_id == leaving_section
    {
        memory.insert(leaving_section.to_owned(), current_focus.to_owned());
    }
    focus_or_fallback(
        std::slice::from_ref(&target),
        memory.get(target_section).map(String::as_str),
        FocusDirection::Forward,
    )
}
