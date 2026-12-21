//! Host-neutral read-only descriptions for rack macros with automation.
//!
//! A rack macro has a stored manual base. When a host automation lane exists,
//! the value at the transport cursor can differ from that base. Hosts own the
//! document, lane evaluation, transport, bypass state and publication; this
//! module only formats the supplied observation consistently for native and
//! plug-in control chrome/accessibility. It does not infer automation state or
//! duplicate lane compilation, modulation or DSP.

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
        Ok(())
    }

    pub fn summary(&self) -> String {
        format!(
            "{} {} → {}",
            self.caption,
            plain_unit_text(self.start, &self.unit),
            plain_unit_text(self.end, &self.unit)
        )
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
    };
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
    let target_sentence = if target_summary.is_empty() {
        "No mapped target units are available.".into()
    } else {
        format!("Mapped target ranges are {target_summary}.")
    };
    let accessibility_description =
        format!("{summary}. Macro values are percentages. {target_sentence} {state_text}.");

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
