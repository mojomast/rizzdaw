//! Read-only comparison of two saved Forge presets.
//!
//! Both saved patches are parsed into ordinary VM drafts and compared with the
//! canonical [`DraftCompare`] used by the Forge editor. No host draft,
//! document, engine or audio state is borrowed or mutated: the temporary
//! drafts exist only for the duration of one comparison.
use rizz_vm::forge::compare::DraftCompare;
use rizz_vm::forge::control::control_section;
use rizz_vm::forge::{Draft, Preset, Target};
use serde_json::Value;

/// One canonical scalar difference between saved presets A and B.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ScalarDiff {
    pub key: &'static str,
    pub caption: String,
    pub a: String,
    pub b: String,
}

/// One modulation-matrix slot difference between saved presets A and B.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RouteDiff {
    pub slot: u64,
    pub a: String,
    pub b: String,
}

/// Truthful saved-preset A/B difference summary. Counts and rows come from the
/// shared draft comparison; this adapter only names the two saved sides and
/// adds slot-level route descriptions for presentation.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PresetDiff {
    pub scalar_change_count: usize,
    pub route_change_count: usize,
    pub rate_pattern_change_count: usize,
    pub details: Vec<ScalarDiff>,
    pub omitted_change_count: usize,
    pub route_details: Vec<RouteDiff>,
    pub preset_identity_changed: bool,
    pub patches_equal: bool,
}

impl PresetDiff {
    pub(super) fn sound_change_count(&self) -> usize {
        self.scalar_change_count + self.route_change_count + self.rate_pattern_change_count
    }

    pub(super) fn identical_sound(&self) -> bool {
        self.sound_change_count() == 0
    }

    pub(super) fn identical_message(&self) -> &'static str {
        if self.patches_equal {
            "Identical — both saved presets contain the same patch data."
        } else if self.preset_identity_changed {
            "Identical sound parameters — no scalar, route or rate-pattern differences. Saved files differ only in label or JSON representation, not sound settings."
        } else {
            "Identical sound parameters — no scalar, route or rate-pattern differences. Saved JSON differs only in representation, not sound settings."
        }
    }

    pub(super) fn summary(&self) -> String {
        if self.identical_sound() {
            return "Identical sound parameters".into();
        }
        let mut parts = vec![
            format!(
                "{} scalar{}",
                self.scalar_change_count,
                plural(self.scalar_change_count)
            ),
            format!(
                "{} route{}",
                self.route_change_count,
                plural(self.route_change_count)
            ),
        ];
        if self.rate_pattern_change_count > 0 {
            parts.push(format!(
                "{} rate pattern{}",
                self.rate_pattern_change_count,
                plural(self.rate_pattern_change_count)
            ));
        }
        let mut text = format!("{} differ", parts.join(", "));
        if self.preset_identity_changed {
            text.push_str(" · preset label metadata also differs");
        }
        text
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Synthetic target for the temporary drafts. Its identity never reaches a
/// document or slot; it only satisfies Draft/DraftCompare session validation.
pub(super) fn neutral_target() -> Target {
    Target {
        track: rizz_core::TrackId::new(),
        slot: rizz_core::DeviceId::new(),
        revision: 0,
    }
}

/// Compare two validated saved patch strings without touching host state.
pub(super) fn compare_presets(
    target: Target,
    a_name: &str,
    a_json: &str,
    b_name: &str,
    b_json: &str,
) -> Result<PresetDiff, String> {
    let patch_a: Value = serde_json::from_str(a_json)
        .map_err(|error| format!("Saved preset A “{a_name}” is unreadable: {error}"))?;
    let patch_b: Value = serde_json::from_str(b_json)
        .map_err(|error| format!("Saved preset B “{b_name}” is unreadable: {error}"))?;
    let patches_equal = patch_a == patch_b;
    let mut draft = Draft::new(target, patch_a)
        .map_err(|error| format!("Saved preset A “{a_name}” is incompatible: {error}"))?;
    let preset_b = Preset {
        name: b_name.to_owned(),
        patch: patch_b,
        mappings: Vec::new(),
    };
    draft
        .select(&preset_b)
        .map_err(|error| format!("Saved preset B “{b_name}” is incompatible: {error}"))?;
    let mut compare = DraftCompare::new();
    let view = compare
        .view(&draft)
        .map_err(|error| format!("Cannot compare saved presets: {error}"))?;
    let mut details = Vec::with_capacity(view.changes.len());
    for change in &view.changes {
        let caption = match control_section(change.key) {
            Some(section) => format!("{} · {}", section.title(), change.key),
            None => change.key.to_owned(),
        };
        details.push(ScalarDiff {
            key: change.key,
            caption,
            a: change.loaded.clone(),
            b: change.draft.clone(),
        });
    }
    let mut route_details = Vec::new();
    let a_patch = draft.original();
    let b_patch = draft.patch();
    for slot in 1..=16 {
        let route_a = route_row(a_patch, slot);
        let route_b = route_row(b_patch, slot);
        if route_a != route_b {
            route_details.push(RouteDiff {
                slot,
                a: describe_route(route_a),
                b: describe_route(route_b),
            });
        }
    }
    Ok(PresetDiff {
        scalar_change_count: view.scalar_change_count,
        route_change_count: view.route_change_count,
        rate_pattern_change_count: view.rate_pattern_change_count,
        details,
        omitted_change_count: view.omitted_change_count,
        route_details,
        preset_identity_changed: view.preset_identity_changed,
        patches_equal,
    })
}

fn route_row(patch: &Value, slot: u64) -> Option<&Value> {
    patch
        .get("route")?
        .as_array()?
        .iter()
        .find(|row| row["slot"] == slot)
}

fn describe_route(row: Option<&Value>) -> String {
    let Some(row) = row else {
        return "empty".into();
    };
    let via = row["via"]
        .as_str()
        .map(|value| format!(" via {value}"))
        .unwrap_or_default();
    format!(
        "{}{via} → {} ({:+.1}%)",
        row["source"].as_str().unwrap_or_default(),
        row["dest"].as_str().unwrap_or_default(),
        row["depth"].as_f64().unwrap_or_default() * 100.
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_patch_data_is_reported_as_identical() {
        let patch = r#"{"version":1,"preset":"Alpha","set":{"filter1.cutoff":0.25}}"#;
        let diff = compare_presets(neutral_target(), "Alpha", patch, "Alpha", patch).unwrap();
        assert!(diff.identical_sound());
        assert!(diff.patches_equal);
        assert!(!diff.preset_identity_changed);
        assert_eq!(diff.scalar_change_count, 0);
        assert_eq!(diff.route_change_count, 0);
        assert_eq!(diff.rate_pattern_change_count, 0);
        assert!(diff.details.is_empty());
        assert!(diff.route_details.is_empty());
        assert!(diff.summary().contains("Identical"));
        assert!(diff.identical_message().contains("same patch data"));
        assert_eq!(
            diff.sound_change_count(),
            diff.scalar_change_count + diff.route_change_count + diff.rate_pattern_change_count
        );
    }

    #[test]
    fn explicit_and_omitted_representations_are_identical_sound_not_fake_diffs() {
        let a = r#"{"version":1,"preset":"Reed","set":{"lfo1.pattern":{"mode":"reset","steps":[{"length":"1/2","rate":"1/4"}]}}}"#;
        let b = r#"{"version":1,"preset":"Reed","set":{"lfo1.pattern":{"steps":[{"length":"1/2","rate":"1/4"}]}}}"#;
        let diff = compare_presets(neutral_target(), "Reed A", a, "Reed B", b).unwrap();
        assert!(diff.identical_sound());
        assert!(!diff.patches_equal);
        assert!(!diff.preset_identity_changed);
        assert_eq!(diff.scalar_change_count, 0);
        assert_eq!(diff.route_change_count, 0);
        assert_eq!(diff.rate_pattern_change_count, 0);
        assert!(
            diff.identical_message()
                .contains("Identical sound parameters")
        );
        assert!(diff.identical_message().contains("representation"));
    }

    #[test]
    fn different_labels_with_equal_sound_are_reported_honestly() {
        let a = r#"{"version":1,"preset":"Alpha","set":{"osc1.pos":0.2}}"#;
        let b = r#"{"version":1,"preset":"Beta","set":{"osc1.pos":0.2}}"#;
        let diff = compare_presets(neutral_target(), "Alpha", a, "Beta", b).unwrap();
        assert!(diff.identical_sound());
        assert!(!diff.patches_equal);
        assert!(diff.preset_identity_changed);
        assert!(
            diff.identical_message()
                .contains("Identical sound parameters")
        );
        assert!(diff.identical_message().contains("label"));
    }

    #[test]
    fn scalar_differences_use_canonical_readouts() {
        let a = r#"{"version":1,"preset":"Alpha","set":{"filter1.cutoff":0.25}}"#;
        let b = r#"{"version":1,"preset":"Beta","set":{"filter1.cutoff":0.75}}"#;
        let diff = compare_presets(neutral_target(), "Alpha", a, "Beta", b).unwrap();
        assert!(!diff.identical_sound());
        assert_eq!(diff.scalar_change_count, 1);
        assert_eq!(diff.route_change_count, 0);
        assert_eq!(diff.rate_pattern_change_count, 0);
        assert!(diff.preset_identity_changed);
        assert_eq!(diff.details.len(), 1);
        assert_eq!(diff.details[0].key, "filter1.cutoff");
        assert!(diff.details[0].caption.contains("filter1.cutoff"));
        assert_ne!(diff.details[0].a, diff.details[0].b);
        assert!(diff.summary().contains("1 scalar"));
        assert!(diff.summary().contains("label"));
    }

    #[test]
    fn route_differences_cover_added_changed_and_removed_slots() {
        let a = r#"{"version":1,"preset":"Alpha","set":{},"route":[
            {"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.4},
            {"slot":2,"source":"env1","dest":"osc1.level","depth":0.2}
        ]}"#;
        let b = r#"{"version":1,"preset":"Beta","set":{},"route":[
            {"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.5},
            {"slot":3,"source":"env2","dest":"osc1.level","depth":-0.2}
        ]}"#;
        let diff = compare_presets(neutral_target(), "Alpha", a, "Beta", b).unwrap();
        assert!(!diff.identical_sound());
        assert_eq!(diff.route_change_count, 3);
        assert_eq!(diff.route_details.len(), 3);
        assert_eq!(
            diff.route_details
                .iter()
                .map(|r| r.slot)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(diff.route_details[0].a.contains("+40.0%"));
        assert!(diff.route_details[0].b.contains("+50.0%"));
        assert_eq!(diff.route_details[1].b, "empty");
        assert_eq!(diff.route_details[2].a, "empty");
        assert!(diff.summary().contains("3 routes"));
    }

    #[test]
    fn rate_pattern_topology_is_counted_without_inventing_rows() {
        let a = r#"{"version":1,"preset":"Alpha","set":{"lfo1.pattern":{"steps":[{"length":"1/2","rate":"1/4"}]}}}"#;
        let b = r#"{"version":1,"preset":"Alpha","set":{"lfo1.pattern":{"mode":"continuous","steps":[{"length":"1/2","rate":"1/4"}]}}}"#;
        let diff = compare_presets(neutral_target(), "Alpha", a, "Alpha", b).unwrap();
        assert!(!diff.identical_sound());
        assert_eq!(diff.scalar_change_count, 0);
        assert_eq!(diff.route_change_count, 0);
        assert_eq!(diff.rate_pattern_change_count, 1);
        assert!(diff.details.is_empty());
        assert!(diff.summary().contains("1 rate pattern"));
    }

    #[test]
    fn incompatible_or_unreadable_presets_fail_without_a_diff() {
        let good = r#"{"version":1,"preset":"Alpha","set":{"osc1.pos":0.2}}"#;
        let bad_version = r#"{"version":2,"preset":"Future","set":{}}"#;
        let bad_value = r#"{"version":1,"preset":"Broken","set":{"osc1.pos":2}}"#;
        assert!(
            compare_presets(neutral_target(), "Alpha", good, "Future", bad_version)
                .unwrap_err()
                .contains("Saved preset B")
        );
        assert!(
            compare_presets(neutral_target(), "Broken", bad_value, "Alpha", good)
                .unwrap_err()
                .contains("Saved preset A")
        );
        assert!(
            compare_presets(neutral_target(), "Unreadable", "{not json", "Alpha", good)
                .unwrap_err()
                .contains("Saved preset A")
        );
    }
}
