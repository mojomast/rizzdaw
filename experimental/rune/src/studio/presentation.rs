//! Native scalar rows for **host-bound** Manifold parameters. The MIT golden
//! fixtures are optional DevicePresentation v1 hints. They are not the pinned
//! JS DeviceSurface tree (`present` / `toPresentation`): no path lookup,
//! executable views or dynamic control creation. Only the host can issue edits.
use rizzdaw_rune::design::{CAPTION, Tokens};
use rune::{El, Key, row, text};
use serde_json::Value;
use std::sync::OnceLock;

#[cfg(feature = "workspace-experimental")]
#[path = "presentation/workspace.rs"]
mod workspace;
#[cfg(feature = "workspace-experimental")]
pub(crate) use workspace::{grain_handles, string_rows};

#[derive(Clone, Copy, PartialEq)]
enum Device {
    Strings,
    Grain,
}

impl Device {
    fn fixture(self) -> &'static Value {
        static STRINGS: OnceLock<Value> = OnceLock::new();
        static GRAIN: OnceLock<Value> = OnceLock::new();
        let (cache, json) = match self {
            Self::Strings => (
                &STRINGS,
                include_str!("../../fixtures/plucked-string_presentation_v1.json"),
            ),
            Self::Grain => (
                &GRAIN,
                include_str!("../../fixtures/granulator_presentation_v1.json"),
            ),
        };
        cache.get_or_init(|| serde_json::from_str(json).unwrap_or_default())
    }
}

/// No binding by presentation label, group, widget or array order. In
/// particular, poly voice frequency/trigger and source-only freeze, enable
/// and wet mix have no representation here even if a hint calls them user.
#[derive(Clone, Copy)]
struct Binding {
    device: Device,
    key: &'static str,
    caption: &'static str,
    min: f32,
    max: f32,
    default: f32,
    step: f32,
}

struct Hint<'a> {
    label: &'a str,
    help: &'a str,
    unit: &'a str,
    factor: f32,
}

fn unique<'a>(list: &'a Value, field: &str, id: u64) -> Option<&'a Value> {
    let mut found = list.as_array()?.iter().filter(|p| p[field] == id);
    let row = found.next()?;
    found.next().is_none().then_some(row)
}

fn caption(value: &Value, max: usize) -> Option<&str> {
    let s = value.as_str()?.trim();
    (!s.is_empty() && s.len() <= max && !s.contains(char::is_control)).then_some(s)
}

impl Binding {
    fn identity(self) -> Option<u64> {
        Some(match (self.device, self.key) {
            (Device::Strings, "decay") => 1,
            (Device::Strings, "brightness") => 2,
            (Device::Strings, "pickPosition") => 3,
            (Device::Strings, "stiffness") => 4,
            (Device::Strings, "bowPressure") => 5,
            (Device::Strings, "stereoWidth") => 6,
            (Device::Strings, "level") => 7,
            (Device::Grain, "position") => 2,
            (Device::Grain, "spray") => 4,
            (Device::Grain, "regionStart") => 9,
            (Device::Grain, "regionEnd") => 10,
            _ => return None,
        })
    }

    fn hint(self, data: &Value) -> Option<Hint<'_>> {
        let id = self.identity()?;
        let (kind, mode) = match self.device {
            Device::Strings => ("manifold/plucked-string", "poly-voice"),
            Device::Grain => ("manifold/granulator", "source-only"),
        };
        let spec = &data["presentation"];
        let descriptor = &data["descriptor"];
        if data["fixture_kind"] != "manifold_device_presentation_golden_v1"
            || spec["schema_version"] != 1
            || descriptor["schemaVersion"] != 1
            || spec["device_type_id"] != kind
            || descriptor["typeId"] != kind
            || spec["device_version"] != "0.1.0"
            || descriptor["version"] != "0.1.0"
        {
            return None;
        }
        let def = unique(&descriptor["parameters"], "id", id)?;
        let hint = unique(&spec["parameters"], "param_id", id)?;
        let mut roles = hint["mode_roles"]
            .as_array()?
            .iter()
            .filter(|r| r["mode"] == mode);
        let role = roles.next().map_or(&hint["role"], |r| &r["role"]);
        let (unit, factor, scale) = match self.key {
            "decay" => ("s", 1., "logarithmic"),
            "level" => ("x", 1., "linear"),
            _ => ("%", 100., "linear"),
        };
        if def["name"] != self.key
            || def["discrete"] != false
            || def["min"].as_f64()? as f32 != self.min
            || def["max"].as_f64()? as f32 != self.max
            || def["default"].as_f64()? as f32 != self.default
            || role != "user"
            || roles.next().is_some()
            || !matches!(hint["widget"].as_str()?, "slider" | "knob" | "region_bound")
            || !hint["choices"].as_array()?.is_empty()
            || hint["scale"]["kind"] != scale
            || hint["unit"] != unit
            || hint["display_scale"].as_f64()? != factor
            || hint["step"]["units"] != "raw_factory"
        {
            return None;
        }
        Some(Hint {
            label: caption(&hint["label"], 24)?,
            help: match self.key {
                "bowPressure" => "At zero, Bow attacks are silent.",
                _ => caption(&hint["help"], 200)?,
            },
            unit: hint["unit"].as_str()?,
            factor: factor as f32,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Edit {
    Nudge(f32),
    Set(f32),
}

/// One compact Rune control for two passive hosts. The range and AT writes
/// use display units; reducer steps always stay in their original raw units.
/// No thumb: decay's logarithmic pointer geometry isn't a linear fraction.
fn scalar<S: 'static>(
    t: Tokens,
    id: String,
    binding: Binding,
    value: Option<f32>,
    edit: impl Fn(&mut S, Edit) + Clone + 'static,
) -> El {
    let b = binding;
    let Some(value) =
        value.filter(|v| b.identity().is_some() && b.min < b.max && (b.min..=b.max).contains(v))
    else {
        let message = format!("{} unavailable", b.caption);
        return text(message.clone())
            .key(id)
            .font(CAPTION)
            .color(t.secondary)
            .label(message)
            .disabled(true);
    };
    // Invalid optional metadata degrades just this row to the known host
    // control in raw units. Never infer percent from a zero-to-one domain.
    let hint = b.hint(b.device.fixture()).unwrap_or(Hint {
        label: b.caption,
        help: "Raw value.",
        unit: "",
        factor: 1.,
    });
    let strings = b.device == Device::Strings;
    let name = if strings { "Strings" } else { "Grain" };
    let reset = if strings { " Delete resets." } else { "" };
    let factor = hint.factor;
    let display = move |v: f32| f64::from(v * factor);
    let value_text = if hint.unit.is_empty() {
        value.to_string()
    } else {
        format!("{} {}", value * factor, hint.unit)
    };
    let step = edit.clone();
    let set = edit.clone();
    let mut label = text(hint.label).font(CAPTION).color(t.text);
    if strings {
        label = label.w(110.);
    }
    let mut face = row()
        .key(id)
        .center_y()
        .gap(4.)
        .role("slider")
        .label(format!("{name} {}", hint.label))
        .range_value(display(value), display(b.min), display(b.max))
        .range_step(display(b.step))
        .a11y_value(value_text.clone())
        .help(format!(
            "{} Arrows adjust; Shift for fine steps.{reset}",
            hint.help
        ))
        .focus_ring(1., 1., t.accent)
        .focusable(true)
        .on_step(move |s: &mut S, delta, _| step(s, Edit::Nudge(delta as f32 * b.step)))
        .on_set_value(move |s: &mut S, v, _| {
            if (display(b.min)..=display(b.max)).contains(&v) {
                set(s, Edit::Set((v / f64::from(factor)) as f32));
            }
        })
        .on_key_preview(move |s: &mut S, ev, _| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            let fine = if strings { b.step / 10. } else { b.step / 16. };
            let delta = if ev.mods.shift { fine } else { b.step };
            let action = match ev.key {
                Key::Right | Key::Up => Edit::Nudge(delta),
                Key::Left | Key::Down => Edit::Nudge(-delta),
                Key::Delete | Key::Backspace if strings => Edit::Set(b.default),
                _ => return false,
            };
            edit(s, action);
            true
        })
        .child(label);
    if strings {
        face = face.child(text(value_text).font(CAPTION).color(t.secondary));
    }
    face
}

#[cfg(test)]
#[path = "presentation/tests.rs"]
mod tests;
