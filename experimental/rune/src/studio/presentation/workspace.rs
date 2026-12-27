//! Keep the existing revision-checked UIW11 / cloud reducers, including
//! revision retirement during replacement, authoritative for every write.
use super::{Binding, Device, Edit, El, Tokens, row, scalar};
use crate::workspace_ui::{
    cloud::{
        CloudAction, CloudDrag, CloudHost, CloudModel, CloudTarget, crop_frames, dispatch_cloud,
    },
    strings::{STRING_PARAMS, StringsAction, StringsHost, StringsModel, dispatch_strings},
};
use rune::col;
use rune::tok::space::{S1, S2};

pub(crate) fn string_rows<S: StringsHost + 'static>(t: Tokens, model: &StringsModel) -> El {
    let revision = model.revision;
    let prefix = format!("wui-strings-{}", model.key);
    let mut rows = col().key(format!("{prefix}-params")).gap(S1);
    for (param, &(key, caption, min, max, default, step)) in STRING_PARAMS.iter().enumerate() {
        let binding = Binding {
            device: Device::Strings,
            key,
            caption,
            min,
            max,
            default,
            step,
        };
        let instance = model.key.clone();
        rows = rows.child(scalar(
            t,
            format!("{prefix}-param-{key}"),
            binding,
            Some(model.values[param]),
            move |s: &mut S, edit| {
                let strings = instance.clone();
                dispatch_strings(
                    s,
                    match edit {
                        Edit::Nudge(delta) => StringsAction::Nudge {
                            strings,
                            param,
                            revision,
                            delta,
                        },
                        Edit::Set(value) if value == default => StringsAction::Reset {
                            strings,
                            param,
                            revision,
                        },
                        Edit::Set(value) => StringsAction::Set {
                            strings,
                            param,
                            revision,
                            value,
                        },
                    },
                );
            },
        ));
    }
    rows
}

pub(crate) fn grain_handles<S: CloudHost + 'static>(
    t: Tokens,
    model: &CloudModel,
    gesture: Option<&CloudDrag>,
) -> El {
    use CloudTarget::*;
    let prefix = format!("wui-cloud-{}", model.key);
    let revision = model.data_revision;
    let mut handles = row().key(format!("{prefix}-handles")).gap(S2);
    for (target, key, caption, default) in [
        (CropStart, "regionStart", "crop start", 0.),
        (CropEnd, "regionEnd", "crop end", 1.),
        (Position, "position", "position", 0.5),
        (Spray, "spray", "spray", 0.2),
    ] {
        let binding = Binding {
            device: Device::Grain,
            key,
            caption,
            min: 0.,
            max: 1.,
            default,
            step: 1. / 256.,
        };
        let id = format!("{prefix}-handle-{}", caption.replace(' ', "-"));
        let read = move |m: &CloudModel| match target {
            CropStart => m.crop_start,
            CropEnd => m.crop_end,
            Position => m.position,
            Spray => m.spray,
        };
        let value = gesture
            .filter(|d| d.target == target)
            .map_or_else(|| read(model), |d| d.current);
        let instance = model.key.clone();
        let unavailable = model.frame_count == 0
            || (matches!(target, Position | Spray)
                && !crop_frames(model).is_some_and(|(_, len)| len > 1.));
        handles = handles.child(scalar(
            t,
            id,
            binding,
            (!unavailable).then_some(value),
            move |s: &mut S, edit| {
                let Some(current) = s.cloud_model(&instance) else {
                    return;
                };
                if s.cloud_ui().drag.is_some() {
                    return;
                }
                let delta = match edit {
                    Edit::Nudge(delta) => delta,
                    Edit::Set(value) => value - read(current),
                };
                dispatch_cloud(
                    s,
                    CloudAction::Nudge {
                        cloud: instance.clone(),
                        target,
                        delta,
                        revision,
                    },
                );
            },
        ));
    }
    handles
}
