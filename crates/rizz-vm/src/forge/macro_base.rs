//! Host-neutral read-only descriptions for rack macros with automation.
//!
//! A rack macro has a stored manual base. When a host automation lane exists,
//! the value at the transport cursor can differ from that base. Hosts own the
//! document, lane evaluation, transport, mapping curve, bypass state and
//! publication; this module only formats the supplied observation consistently
//! for native and plug-in control chrome/accessibility. It does not infer
//! automation state, interpolate target values, or duplicate lane compilation,
//! modulation or DSP.

use crate::forge::Preset;
use rizz_dsp::forge::params::{Taper, V1};
use serde::Serialize;

use super::control::rotary_control_caption;

/// Host-observed automation at the current transport cursor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroAutomationCursor {
    /// No automation lane exists for this macro.
    NoLane,
    /// A lane exists but has no value before its first point at this cursor.
    NoValueAtCursor,
    /// Transport is stopped. The value is fixed at the cursor, not advancing.
    Stopped(f64),
    /// Transport is playing and this is the lane value at the current cursor.
    Playing(f64),
}

impl MacroAutomationCursor {
    pub fn value(self) -> Option<f64> {
        match self {
            Self::Stopped(value) | Self::Playing(value) => Some(value),
            Self::NoLane | Self::NoValueAtCursor => None,
        }
    }

    pub fn validate(self) -> Result<Self, String> {
        if let Some(value) = self.value()
            && !valid_normalized(value)
        {
            return Err("Automated macro value must be normalized 0–1".into());
        }
        Ok(self)
    }
}

fn valid_normalized(value: f64) -> bool {
    value.is_finite() && (0. ..=1.).contains(&value)
}

/// One host-known target mapping attached to a macro. Endpoints are physical
/// descriptor units and preserve direction, so an inverted sweep is shown as
/// supplied rather than sorted into a low/high range.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroTargetMapping {
    pub target: String,
    pub caption: String,
    pub start: f64,
    pub end: f64,
    pub unit: String,
    /// Host-evaluated physical value at the current macro input. `None` means
    /// the host cannot know it; the shared contract must say unavailable rather
    /// than inferring a value by interpolating the endpoints.
    pub current: Option<f64>,
}

impl MacroTargetMapping {
    pub fn validate(&self) -> Result<(), String> {
        if self.target.trim().is_empty() {
            return Err("Macro target mapping missing target".into());
        }
        if self.caption.trim().is_empty() {
            return Err(format!(
                "{}: macro target mapping missing caption",
                self.target
            ));
        }
        if !self.start.is_finite() || !self.end.is_finite() {
            return Err(format!(
                "{}: macro target endpoints must be finite",
                self.target
            ));
        }
        if self.start == self.end {
            return Err(format!(
                "{}: macro target endpoints must be distinct",
                self.target
            ));
        }
        if let Some(current) = self.current {
            if !current.is_finite() {
                return Err(format!(
                    "{}: macro target current value must be finite",
                    self.target
                ));
            }
            let low = self.start.min(self.end);
            let high = self.start.max(self.end);
            let tolerance = 1e-12 * high.abs().max(low.abs()).max(1.);
            if current < low - tolerance || current > high + tolerance {
                return Err(format!(
                    "{}: macro target current value must stay within the supplied endpoint span",
                    self.target
                ));
            }
            if let Some(descriptor) =
                V1::get(self.target.strip_prefix("forge.").unwrap_or(&self.target))
                && matches!(descriptor.taper, Taper::Linear | Taper::Log)
                && descriptor.normalize(current).is_none()
            {
                return Err(format!(
                    "{}: macro target current value is outside the canonical descriptor range",
                    self.target
                ));
            }
        }
        Ok(())
    }

    fn display_target(&self) -> &str {
        self.target.strip_prefix("forge.").unwrap_or(&self.target)
    }

    pub fn summary(&self) -> String {
        format!(
            "{} · {} {} → {}",
            self.caption,
            self.display_target(),
            plain_unit_text(self.start, &self.unit),
            plain_unit_text(self.end, &self.unit)
        )
    }

    pub fn current_text(&self) -> String {
        self.current
            .map(|current| plain_unit_text(current, &self.unit))
            .unwrap_or_else(|| "unavailable".into())
    }

    pub fn value_summary(&self) -> String {
        format!(
            "{} · {} current {} within {} → {}",
            self.caption,
            self.display_target(),
            self.current_text(),
            plain_unit_text(self.start, &self.unit),
            plain_unit_text(self.end, &self.unit)
        )
    }
}

/// Machine-readable presentation of one host-supplied current target value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroTargetValueView {
    pub target: String,
    pub caption: String,
    pub start: f64,
    pub end: f64,
    pub unit: String,
    pub inverted: bool,
    pub current: Option<f64>,
    pub available: bool,
    pub current_text: String,
    pub summary: String,
}

impl MacroTargetValueView {
    pub fn new(mapping: &MacroTargetMapping) -> Self {
        Self {
            target: mapping.target.clone(),
            caption: mapping.caption.clone(),
            start: mapping.start,
            end: mapping.end,
            unit: mapping.unit.clone(),
            inverted: mapping.end < mapping.start,
            current: mapping.current,
            available: mapping.current.is_some(),
            current_text: mapping.current_text(),
            summary: mapping.value_summary(),
        }
    }
}

/// Build a validated mapping description for a continuous canonical Forge
/// target. `target` may be either `filter1.cutoff` or the rack-qualified
/// `forge.filter1.cutoff` form.
pub fn forge_macro_target_mapping(
    target: &str,
    start: f64,
    end: f64,
) -> Result<MacroTargetMapping, String> {
    let key = target.strip_prefix("forge.").unwrap_or(target);
    let descriptor = V1::get(key).ok_or_else(|| format!("{target}: unknown Forge target"))?;
    if !matches!(descriptor.taper, Taper::Linear | Taper::Log) {
        return Err(format!("{target}: expected a continuous Forge target"));
    }
    if descriptor.normalize(start).is_none() || descriptor.normalize(end).is_none() {
        return Err(format!(
            "{target}: endpoints must be within {}–{} {}",
            descriptor.min, descriptor.max, descriptor.unit
        ));
    }
    let mapping = MacroTargetMapping {
        target: target.into(),
        caption: rotary_control_caption(key).unwrap_or(key).into(),
        start,
        end,
        unit: descriptor.unit.into(),
        current: None,
    };
    mapping.validate()?;
    Ok(mapping)
}

/// Build a canonical Forge target mapping with the host-evaluated physical
/// value at the current macro input. The value is host input evidence, not a
/// shared interpolation of the endpoints.
pub fn forge_macro_target_mapping_with_value(
    target: &str,
    start: f64,
    end: f64,
    current: f64,
) -> Result<MacroTargetMapping, String> {
    let mut mapping = forge_macro_target_mapping(target, start, end)?;
    mapping.current = Some(current);
    mapping.validate()?;
    Ok(mapping)
}

/// Host-supplied read-only state for one rack macro control.
#[derive(Clone, Debug, PartialEq)]
pub struct MacroBaseObservation {
    /// Stored normalized manual/base macro value.
    pub manual: f64,
    /// Host lane value at the transport cursor, when one exists.
    pub automation: MacroAutomationCursor,
    /// The rack/mapping bank is bypassed, so manual and automated values are dormant.
    pub bypassed: bool,
    /// Target mappings using this macro. Empty means the macro is unmapped.
    pub mappings: Vec<MacroTargetMapping>,
}

/// Which value feeds the mappings when the macro is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroBaseInputSource {
    ManualBase,
    AutomationCursor,
}

/// Whether the displayed macro value currently drives mapped targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroBaseDriveState {
    Active,
    Unmapped,
    Bypassed,
}

/// Canonical read-only description for one macro control.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroBaseDescription {
    pub manual: f64,
    pub manual_text: String,
    pub automated: Option<f64>,
    pub automated_text: Option<String>,
    pub automation: MacroAutomationCursor,
    /// Value fed to active mappings; automation at the cursor when present,
    /// otherwise the stored manual base. Hosts choose whether the editable
    /// control position follows this input or remains the manual base.
    pub input_value: f64,
    pub input_source: MacroBaseInputSource,
    pub drive_state: MacroBaseDriveState,
    pub active: bool,
    pub bypassed: bool,
    pub mapped: bool,
    pub value_text: String,
    pub summary: String,
    pub state_text: String,
    pub target_summary: String,
    pub target_values: Vec<MacroTargetValueView>,
    pub target_value_summary: String,
    pub accessibility_description: String,
}

pub fn percent_text(value: f64) -> String {
    format!("{:.1}%", value * 100.)
}

fn plain_unit_text(value: f64, unit: &str) -> String {
    match unit {
        "r" => format!("{value:.3}"),
        "s" if value < 1. => format!("{:.1} ms", value * 1000.),
        "Hz" if value >= 1000. * (1. - 1e-12) => format!("{:.3} kHz", value / 1000.),
        "" => format!("{value:.2}"),
        "%" => format!("{value:.2}%"),
        unit => format!("{value:.2} {unit}"),
    }
}

/// Build the canonical read-only description. Invalid host observations are
/// rejected rather than clamped because a control must not invent a value that
/// was never measured or stored.
pub fn macro_base_description(
    observation: &MacroBaseObservation,
) -> Result<MacroBaseDescription, String> {
    if !valid_normalized(observation.manual) {
        return Err("Manual macro value must be normalized 0–1".into());
    }
    let automation = observation.automation.validate()?;
    for mapping in &observation.mappings {
        mapping.validate()?;
    }

    let automated = automation.value();
    let input_source = if automated.is_some() {
        MacroBaseInputSource::AutomationCursor
    } else {
        MacroBaseInputSource::ManualBase
    };
    let input_value = automated.unwrap_or(observation.manual);
    let mapped = !observation.mappings.is_empty();
    let drive_state = if observation.bypassed {
        MacroBaseDriveState::Bypassed
    } else if mapped {
        MacroBaseDriveState::Active
    } else {
        MacroBaseDriveState::Unmapped
    };

    let manual_text = format!("manual base {}", percent_text(observation.manual));
    let automated_text = automated.map(|value| {
        let value = percent_text(value);
        match automation {
            MacroAutomationCursor::Stopped(_) => {
                format!("automated {value} held at the stopped cursor")
            }
            MacroAutomationCursor::Playing(_) => {
                format!("automated {value} at the playing cursor")
            }
            MacroAutomationCursor::NoLane | MacroAutomationCursor::NoValueAtCursor => {
                format!("automated {value}")
            }
        }
    });

    let mut summary_parts = Vec::new();
    if observation.bypassed {
        summary_parts.push("Bypassed".to_owned());
    } else if !mapped {
        summary_parts.push("Unmapped".to_owned());
    }
    if let Some(text) = &automated_text {
        summary_parts.push(text.clone());
    } else {
        summary_parts.push(format!("manual {}", percent_text(observation.manual)));
        match automation {
            MacroAutomationCursor::NoLane => summary_parts.push("no automation lane".into()),
            MacroAutomationCursor::NoValueAtCursor => {
                summary_parts.push("automation lane has no value at the cursor".into())
            }
            MacroAutomationCursor::Stopped(_) | MacroAutomationCursor::Playing(_) => {}
        }
    }
    if automated.is_some() {
        summary_parts.push(manual_text.clone());
    }
    let mut summary = summary_parts.join(" · ");
    if summary.starts_with('a') || summary.starts_with('m') {
        summary.replace_range(..1, &summary[..1].to_uppercase());
    }
    if observation.bypassed {
        summary.push_str("; target mappings are dormant");
    }

    let state_text = match drive_state {
        MacroBaseDriveState::Active => match automation {
            MacroAutomationCursor::Stopped(_) => {
                "Automation is held at the stopped cursor and is not advancing".into()
            }
            MacroAutomationCursor::Playing(_) => {
                "Automation at the playing cursor drives the mapped targets".into()
            }
            MacroAutomationCursor::NoLane => "Manual base drives the mapped targets".into(),
            MacroAutomationCursor::NoValueAtCursor => {
                "Manual base drives the mapped targets because the lane has no cursor value".into()
            }
        },
        MacroBaseDriveState::Unmapped => {
            "No target mappings use this macro, so its value does not affect sound".into()
        }
        MacroBaseDriveState::Bypassed => {
            "Mappings are bypassed; neither the manual base nor automation drives targets".into()
        }
    };

    let target_summary = observation
        .mappings
        .iter()
        .map(MacroTargetMapping::summary)
        .collect::<Vec<_>>()
        .join("; ");
    let target_values = observation
        .mappings
        .iter()
        .map(MacroTargetValueView::new)
        .collect::<Vec<_>>();
    let target_value_summary = target_values
        .iter()
        .map(|value| value.summary.clone())
        .collect::<Vec<_>>()
        .join("; ");
    let target_sentence = if target_summary.is_empty() {
        "No mapped target units are available.".into()
    } else {
        format!("Mapped target ranges are {target_summary}.")
    };
    let target_value_sentence = if target_value_summary.is_empty() {
        "No current mapped target values are available.".into()
    } else if observation.bypassed {
        format!(
            "Dormant mapped target values at the current input would be {target_value_summary}."
        )
    } else {
        format!("Mapped target values at the current input are {target_value_summary}.")
    };
    let accessibility_description = format!(
        "{summary}. Macro values are percentages. {target_sentence} {target_value_sentence} {state_text}."
    );

    Ok(MacroBaseDescription {
        manual: observation.manual,
        manual_text,
        automated,
        automated_text,
        automation,
        input_value,
        input_source,
        drive_state,
        active: drive_state == MacroBaseDriveState::Active,
        bypassed: observation.bypassed,
        mapped,
        value_text: percent_text(input_value),
        summary,
        state_text,
        target_summary,
        target_values,
        target_value_summary,
        accessibility_description,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapping() -> MacroTargetMapping {
        forge_macro_target_mapping("forge.filter1.cutoff", 200., 8000.).unwrap()
    }

    #[test]
    fn manual_playing_stopped_bypassed_and_unmapped_descriptions_are_distinct() {
        for (automation, needle, display) in [
            (MacroAutomationCursor::NoLane, "no automation lane", "45.0%"),
            (
                MacroAutomationCursor::Playing(0.625),
                "Automated 62.5% at the playing cursor · manual base 45.0%",
                "62.5%",
            ),
            (
                MacroAutomationCursor::Stopped(0.625),
                "Automated 62.5% held at the stopped cursor",
                "62.5%",
            ),
        ] {
            let view = macro_base_description(&MacroBaseObservation {
                manual: 0.45,
                automation,
                bypassed: false,
                mappings: vec![mapping()],
            })
            .unwrap();
            assert!(view.summary.contains(needle), "{}", view.summary);
            assert_eq!(view.value_text, display);
            assert!(
                view.accessibility_description
                    .contains("Macro values are percentages")
            );
            assert!(view.target_summary.contains("Hz"));
        }

        let stopped = macro_base_description(&MacroBaseObservation {
            manual: 0.45,
            automation: MacroAutomationCursor::Stopped(0.625),
            bypassed: false,
            mappings: vec![mapping()],
        })
        .unwrap();
        assert!(stopped.state_text.contains("not advancing"));

        let bypassed = macro_base_description(&MacroBaseObservation {
            manual: 0.45,
            automation: MacroAutomationCursor::Playing(0.625),
            bypassed: true,
            mappings: vec![mapping()],
        })
        .unwrap();
        assert!(bypassed.summary.starts_with("Bypassed"));
        assert!(bypassed.summary.contains("dormant"));
        assert!(!bypassed.active);
        assert_eq!(bypassed.drive_state, MacroBaseDriveState::Bypassed);

        let unmapped = macro_base_description(&MacroBaseObservation {
            manual: 0.45,
            automation: MacroAutomationCursor::NoLane,
            bypassed: false,
            mappings: vec![],
        })
        .unwrap();
        assert!(unmapped.summary.starts_with("Unmapped"));
        assert!(!unmapped.active);
        assert!(unmapped.state_text.contains("does not affect sound"));
    }

    #[test]
    fn lane_without_cursor_value_falls_back_to_manual_without_erasing_lane_state() {
        let view = macro_base_description(&MacroBaseObservation {
            manual: 0.45,
            automation: MacroAutomationCursor::NoValueAtCursor,
            bypassed: false,
            mappings: vec![mapping()],
        })
        .unwrap();
        assert_eq!(view.input_source, MacroBaseInputSource::ManualBase);
        assert_eq!(view.value_text, "45.0%");
        assert!(view.summary.contains("no value at the cursor"));
    }

    #[test]
    fn host_supplied_current_values_are_presented_without_shared_interpolation() {
        let mut inverted = forge_macro_target_mapping("forge.filter1.cutoff", 8000., 200.).unwrap();
        inverted.current = Some(1500.);
        let view = macro_base_description(&MacroBaseObservation {
            manual: 0.45,
            automation: MacroAutomationCursor::NoLane,
            bypassed: false,
            mappings: vec![inverted],
        })
        .unwrap();
        assert_eq!(view.target_values[0].current_text, "1.500 kHz");
        assert!(view.target_values[0].inverted);
        assert_eq!(
            view.target_value_summary,
            "Cutoff · filter1.cutoff current 1.500 kHz within 8.000 kHz → 200.00 Hz"
        );

        let missing = macro_base_description(&MacroBaseObservation {
            manual: 0.45,
            automation: MacroAutomationCursor::NoLane,
            bypassed: false,
            mappings: vec![mapping()],
        })
        .unwrap();
        assert!(!missing.target_values[0].available);
        assert_eq!(missing.target_values[0].current_text, "unavailable");
        assert!(
            missing
                .accessibility_description
                .contains("current unavailable")
        );
    }

    #[test]
    fn invalid_current_mapped_values_are_rejected() {
        for current in [f64::NAN, f64::INFINITY, 199.9, 8000.1] {
            assert!(
                forge_macro_target_mapping_with_value("forge.filter1.cutoff", 200., 8000., current)
                    .is_err(),
                "current {current} accepted"
            );
        }
        assert!(
            forge_macro_target_mapping_with_value("forge.filter1.cutoff", 8000., 200., 1500.)
                .is_ok()
        );
    }

    #[test]
    fn invalid_values_and_endpoints_are_rejected() {
        for manual in [-0.1, 1.1, f64::NAN] {
            assert!(
                macro_base_description(&MacroBaseObservation {
                    manual,
                    automation: MacroAutomationCursor::NoLane,
                    bypassed: false,
                    mappings: vec![mapping()],
                })
                .is_err()
            );
        }
        for value in [-0.1, 1.1, f64::NAN] {
            assert!(
                macro_base_description(&MacroBaseObservation {
                    manual: 0.5,
                    automation: MacroAutomationCursor::Playing(value),
                    bypassed: false,
                    mappings: vec![mapping()],
                })
                .is_err()
            );
        }
        assert!(forge_macro_target_mapping("forge.filter1.cutoff", 200., 200.).is_err());
        assert!(forge_macro_target_mapping("forge.filter1.cutoff", -1., 200.).is_err());
        assert!(forge_macro_target_mapping("forge.voice.mode", 0., 1.).is_err());
        assert!(forge_macro_target_mapping("forge.unknown", 0., 1.).is_err());
    }
}

/// Host-neutral macro slot occupancy summary. The canonical registry defines
/// exactly eight macros (`macro1`..`macro8`); target mappings are
/// host-supplied. Occupancy reports per macro in stable numeric order:
/// empty (no assignments), assigned, or inverted when every assignment is
/// inverted — distinguishing genuinely inverted ranges (start > end) from
/// ordinary forward assignments, and never renumbering macros.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroSlotOccupancy {
    pub macro_number: usize,
    pub assigned_count: usize,
    pub inverted_count: usize,
    /// True when at least one assignment is inverted and none are forward.
    pub fully_inverted: bool,
    pub empty: bool,
    pub targets: Vec<String>,
}

/// Per-macro occupancy plus summary text across the eight canonical macros.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroSlotOccupancyView {
    pub slots: Vec<MacroSlotOccupancy>,
    pub text: String,
    pub accessibility_text: String,
}

/// Derive occupancy from host-supplied `(macro_number, mappings)` pairs.
/// Macro numbers outside 1..=8 are rejected, never renumbered.
pub fn macro_slot_occupancy(
    assignments: &[(usize, Vec<MacroTargetMapping>)],
) -> Result<MacroSlotOccupancyView, String> {
    for (macro_number, _) in assignments {
        if !(1..=8).contains(macro_number) {
            return Err("Forge macro occupancy unknown macro".into());
        }
    }
    let mut slots = Vec::with_capacity(8);
    for macro_number in 1..=8_usize {
        let mappings: Vec<&MacroTargetMapping> = assignments
            .iter()
            .filter(|(number, _)| *number == macro_number)
            .flat_map(|(_, mappings)| mappings.iter())
            .collect();
        let assigned_count = mappings.len();
        let inverted_count = mappings
            .iter()
            .filter(|mapping| mapping.start > mapping.end)
            .count();
        let fully_inverted = assigned_count > 0 && inverted_count == assigned_count;
        let empty = assigned_count == 0;
        slots.push(MacroSlotOccupancy {
            macro_number,
            assigned_count,
            inverted_count,
            fully_inverted,
            empty,
            targets: mappings
                .iter()
                .map(|mapping| mapping.target.clone())
                .collect(),
        });
    }
    let assigned = slots.iter().filter(|slot| !slot.empty).count();
    let text = format!("macro occupancy · {assigned} of 8 macros assigned");
    let accessibility_text = format!(
        "{assigned} of the eight macros carry target assignments. {} macros are empty.",
        8 - assigned
    );
    Ok(MacroSlotOccupancyView {
        slots,
        text,
        accessibility_text,
    })
}

/// Host-neutral macro current-value presentation. Macros are live
/// performance state: the patch stores no macro value, so the current
/// position exists only when the host supplies evaluated evidence.
/// Presentation distinguishes unavailable host evaluation from an exact
/// zero rather than displaying a fabricated resting position.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroCurrentView {
    pub macro_index: u8,
    /// Host-evaluated macro position 0..1 when available.
    pub value: Option<f64>,
    /// True exactly when host evaluation evidence is absent.
    pub evaluation_unavailable: bool,
    pub value_text: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only macro current-value presentation from host-supplied evidence.
pub fn macro_current_view(
    macro_index: u8,
    host_evaluated: Option<f64>,
    bounds: super::control::LogicalRect,
) -> Result<MacroCurrentView, String> {
    if !(1..=8).contains(&macro_index) {
        return Err(format!("unknown macro {macro_index}"));
    }
    let evaluation_unavailable = host_evaluated.is_none();
    let value_text = match host_evaluated {
        Some(value) => super::control::precision_label(value.clamp(0., 1.), 3),
        None => "unavailable".to_owned(),
    };
    let text = format!("macro {macro_index} · {value_text}");
    let accessibility_text = if evaluation_unavailable {
        format!(
            "Macro {macro_index} current value is unavailable: macros are live performance state the patch does not store, so the position exists only while the host supplies evaluated evidence. This is not zero."
        )
    } else {
        format!(
            "Macro {macro_index} reads {value_text} from host-evaluated evidence; an exact zero means the controller is fully down, distinct from unavailable evaluation."
        )
    };
    Ok(MacroCurrentView {
        macro_index,
        value: host_evaluated,
        evaluation_unavailable,
        value_text,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral factory performance-macro mapping presentation. Wobble
/// and Bass factory presets carry the four canonical performance macros
/// (Wobble Rate, Wobble Depth, Grit, Vowel/Table) mapping to lfo1.sync,
/// matrix.1.depth, filter1.drive and osc1.pos. Custom patches carry no
/// such mapping and are disclosed rather than given fabricated labels.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PresetMorphView {
    pub preset: String,
    /// Canonical macro labels in order when factory-mapped.
    pub labels: Vec<String>,
    /// Canonical target keys in matching order.
    pub targets: Vec<String>,
    /// True when the preset is not a macro-enabled factory preset.
    pub unmapped: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only factory macro mapping exact per canonical expansion.
pub fn preset_morph_view(preset: &Preset, bounds: super::control::LogicalRect) -> PresetMorphView {
    let mapped = !preset.mappings.is_empty();
    let labels: Vec<String> = preset
        .mappings
        .iter()
        .map(|mapping| mapping.label.clone())
        .collect();
    let targets: Vec<String> = preset
        .mappings
        .iter()
        .map(|mapping| mapping.key.clone())
        .collect();
    let unmapped = !mapped;
    let text = if unmapped {
        format!("{} · no performance macros", preset.name)
    } else {
        format!("{} · {} performance macros", preset.name, labels.len())
    };
    let accessibility_text = if unmapped {
        format!(
            "{} carries no factory performance macro mapping; macros are unassigned rather than given fabricated labels.",
            preset.name
        )
    } else {
        format!(
            "{} maps its performance macros exactly: {}.",
            preset.name,
            labels
                .iter()
                .zip(targets.iter())
                .map(|(label, target)| format!("{label} to {target}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    PresetMorphView {
        preset: preset.name.clone(),
        labels,
        targets,
        unmapped,
        text,
        accessibility_text,
        bounds,
    }
}
