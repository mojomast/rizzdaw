//! Keep the existing revision-checked UIW11 / cloud reducers, including
//! revision retirement during replacement, authoritative for every write.
use super::{Binding, CAPTION, Device, Edit, El, Tokens, row, scalar};
use crate::workspace_ui::{
    cloud::{
        CloudAction, CloudDrag, CloudHost, CloudModel, CloudTarget, crop_frames, dispatch_cloud,
    },
    strings::{STRING_PARAMS, StringsAction, StringsHost, StringsModel, dispatch_strings},
};
use rune::tok::space::S1;
use rune::{Key, Mods, col, text};

pub(crate) fn string_rows<S: StringsHost + 'static>(t: Tokens, model: &StringsModel) -> El {
    let revision = model.revision;
    let prefix = format!("wui-strings-{}", model.key);
    // The score and audition controls start 216 points from the strip's
    // left edge, even when the strip itself is 480 points wide.
    let mut rows = col().key(format!("{prefix}-params")).w(204.).gap(S1);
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
        let edit = move |s: &mut S, edit| {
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
        };
        let id = format!("{prefix}-param-{key}");
        let value = model.values[param];
        let saved = model.saved[param];
        if !(min..=max).contains(&value) || !(min..=max).contains(&saved) {
            rows = rows.child(scalar(t, id, binding, None, edit));
            continue;
        }
        let face = scalar(t, id, binding, Some(value), edit.clone());
        let hint = binding.hint(binding.device.fixture());
        let (help, applied) = hint.map_or_else(
            || ("Raw value.", saved.to_string()),
            |h| (h.help, format!("{} {}", saved * h.factor, h.unit)),
        );
        let limit = edit.clone();
        let recall = edit.clone();
        let mut face = face
            .size(204., 19.)
            .radius(3.)
            .hover_fill(t.raised)
            .help(format!(
                "{help} Arrows adjust; Shift for fine steps. Home/End: limits. Enter or double-click recalls {applied}. Delete resets."
            ))
            .on_step_limit(move |s: &mut S, end, _| limit(s, Edit::Set(if end { max } else { min })))
            .on_key(move |s: &mut S, ev, _| {
                if ev.mods != Mods::NONE || ev.key != Key::Enter {
                    return false;
                }
                recall(s, Edit::Set(saved));
                true
            })
            .on_double_press(move |s: &mut S, _: &mut rune::Tx| edit(s, Edit::Set(saved)));
        if saved != value {
            face = face.fill(t.accent.alpha(0.12)).child(
                text("•")
                    .font(CAPTION)
                    .color(t.accent)
                    .absolute(192., 1.)
                    .a11y_hidden(),
            );
        }
        rows = rows.child(face);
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
    // CloudSize::Standard reserves one 480 x 28 row including the parent gap.
    let mut handles = row().key(format!("{prefix}-handles")).gap(4.);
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
        let edge = matches!(target, CropStart | CropEnd);
        let value = gesture
            .filter(|d| d.cloud == model.key && d.revision == revision && d.target == target)
            .map_or_else(|| read(model), |d| d.current);
        let frames = model.frame_count as f64;
        let Some((start, len)) = crop_frames(model).filter(|&(_, len)| {
            !model.peaks.is_empty()
                && (0.0..=1.0).contains(&model.crop_start)
                && (model.crop_start..=1.0).contains(&model.crop_end)
                && (0.0..=1.0).contains(&value)
                && len >= 2.
        }) else {
            handles = handles.child(
                scalar(t, id, binding, None, |_: &mut S, _| {})
                    .w(116.)
                    .truncate(),
            );
            continue;
        };
        let hint = binding.hint(binding.device.fixture());
        let (name, help, factor, unit) = hint.map_or((caption, "Raw value.", 1., ""), |h| {
            (h.label, h.help, h.factor, h.unit)
        });
        // Frame offsets here are relative to the supplied waveform. The
        // separate project entry fields own absolute native media frames.
        let (short, lo, hi) = match target {
            CropStart => ("Start", 0., (start + len - 2.) / frames),
            CropEnd => ("End excl.", (start + 2.) / frames, 1.),
            Position => ("Position", 0., 1.),
            Spray => ("Spray", 0., 1.),
        };
        let (lo, hi) = (lo as f32, hi as f32);
        // A drag crossing the other edge will be refused by the host.
        // Keep the actual edge visible instead of inventing a legal preview.
        let shown = if (lo..=hi).contains(&value) {
            value
        } else {
            read(model)
        };
        let display = move |v: f32| f64::from(v * factor);
        let formatted = if unit.is_empty() {
            shown.to_string()
        } else {
            format!("{:.2}{unit}", display(shown))
        };
        let (readout, spoken, keys) = if edge {
            let frame = (f64::from(shown) * frames).round() as u64;
            (
                format!("{frame} fr"),
                format!(
                    "{formatted}, frame {frame} of {} in waveform",
                    model.frame_count
                ),
                " Page Up/Down: one waveform frame. End is exclusive.",
            )
        } else if target == Position {
            let center = start + f64::from(shown) * (len - 1.);
            (
                formatted.clone(),
                format!("{formatted}, scan center at waveform frame {center:.2}"),
                "",
            )
        } else {
            (
                formatted.clone(),
                format!("{formatted}, random position scatter"),
                "",
            )
        };
        let instance = model.key.clone();
        let edit = move |s: &mut S, edit| {
            let Some(current) = s.cloud_model(&instance) else {
                return;
            };
            if current.data_revision != revision || s.cloud_ui().drag.is_some() {
                return;
            }
            let old = read(current);
            let next = match edit {
                Edit::Nudge(delta) => (old + delta).clamp(lo, hi),
                Edit::Set(value) => value,
            };
            if !(lo..=hi).contains(&next)
                || old == next
                || (edge && (f64::from(old) * frames).round() == (f64::from(next) * frames).round())
            {
                return;
            }
            dispatch_cloud(
                s,
                CloudAction::Nudge {
                    cloud: instance.clone(),
                    target,
                    delta: next - old,
                    revision,
                },
            );
        };
        let step = edit.clone();
        let set = edit.clone();
        let limit = edit.clone();
        let frame_step = if edge { (1. / frames) as f32 } else { 0. };
        let coarse = binding.step.max(frame_step);
        let fine = (binding.step / 16.).max(frame_step);
        handles = handles.child(
            row()
                .key(id)
                .size(116., 22.)
                .center_y()
                .gap(4.)
                .role("slider")
                .label(format!("Grain {name}"))
                .range_value(display(shown), display(lo), display(hi))
                .range_step(display(coarse))
                .a11y_value(spoken.clone())
                .help(format!(
                    "{spoken}. {help} Arrows adjust; Shift for fine steps. Home/End: limits.{keys}"
                ))
                .focusable(true)
                .focus_ring(1., 1., t.accent)
                .radius(3.)
                .fill(t.raised)
                .hover_border(t.accent)
                .child(text(short).font(CAPTION).color(t.text))
                .child(text(readout).font(CAPTION).color(t.accent))
                .on_step(move |s: &mut S, delta, _| step(s, Edit::Nudge(delta as f32 * coarse)))
                .on_step_limit(move |s: &mut S, end, _| {
                    limit(s, Edit::Set(if end { hi } else { lo }))
                })
                .on_set_value(move |s: &mut S, v, _| {
                    if (display(lo)..=display(hi)).contains(&v) {
                        set(s, Edit::Set(((v / f64::from(factor)) as f32).clamp(lo, hi)));
                    }
                })
                .on_key_preview(move |s: &mut S, ev, _| {
                    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                        return false;
                    }
                    let delta = if ev.mods.shift { fine } else { coarse };
                    let action = match ev.key {
                        Key::Right | Key::Up => Edit::Nudge(delta),
                        Key::Left | Key::Down => Edit::Nudge(-delta),
                        Key::PageUp if edge => Edit::Nudge(frame_step),
                        Key::PageDown if edge => Edit::Nudge(-frame_step),
                        Key::Home => Edit::Set(lo),
                        Key::End => Edit::Set(hi),
                        _ => return false,
                    };
                    edit(s, action);
                    true
                }),
        );
    }
    handles
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Score, Studio, grain_panel};
    use rune::{Env, KeyEvent, Runtime};
    use std::{
        path::Path,
        sync::Arc,
        time::{Duration, Instant},
    };

    fn load_clip(width: f32, height: f32) -> anyhow::Result<(Runtime<Studio>, String)> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(Score::load(&path, true)?);
        s.select_clip(0, 0);
        let clip = s.song.doc().tracks()[0].clips()[0].id();
        let (_, range) = s.song.ctl.sampler_region(clip)?;
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut rune::Cx<Studio>| {
                let (w, h) = cx.window_size();
                grain_panel::view(s, cx, w, h)
            },
            (width, height),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("grain-selected-clip");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut loaded = false;
        while !loaded {
            rt.update(|s, tx| loaded = grain_panel::sync(s, tx));
            assert!(Instant::now() < deadline, "clip verification timed out");
            if !loaded {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        let key = rt
            .elements()
            .iter()
            .find_map(|e| {
                let key = e
                    .key
                    .as_deref()?
                    .strip_prefix("wui-cloud-")?
                    .strip_suffix("-surface")?;
                (!e.exiting && key.starts_with("clip-")).then(|| key.to_owned())
            })
            .expect("mounted verified project waveform");
        let model = rt.state.cloud_model(&key).unwrap();
        assert_eq!(model.frame_count, range.len() as u64);
        assert!(model.peaks.iter().any(|(lo, hi)| lo < hi));
        assert!(model.voices.is_empty());
        assert_eq!(
            rt.find("grain-prepare").is_some(),
            cfg!(feature = "manifold-experimental")
        );
        Ok((rt, key))
    }

    fn press(rt: &mut Runtime<Studio>, key: Key, shift: bool) {
        let mut event = KeyEvent::from(key);
        event.mods.shift = shift;
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    #[test]
    fn mounted_grain_handles_use_verified_window_limits_and_reject_retired_keys()
    -> anyhow::Result<()> {
        let (mut rt, key) = load_clip(760., 520.)?;
        let doc = rt.state.song.doc().clone();
        let history = rt.state.song.ctl.undo_stack().undo_len();
        let prefix = format!("wui-cloud-{key}");
        let frames = rt.state.cloud_model(&key).unwrap().frame_count as f64;
        let [left, top, width, height] = rt.presented(&format!("{prefix}-surface")).unwrap().0;
        let tree = rt.accessibility_tree();
        let mut right = left;
        for (suffix, value, help) in [
            ("crop-start", 0., "one waveform frame"),
            ("crop-end", 100., "exclusive"),
            ("position", 50., "within the active crop"),
            ("spray", 0., "Random position scatter"),
        ] {
            let id = format!("{prefix}-handle-{suffix}");
            let [x, y, w, h] = rt.presented(&id).unwrap().0;
            assert!(
                x >= right
                    && x + w <= left + width
                    && y >= top + height
                    && y + h <= top + height + 28.,
                "{id}"
            );
            right = x + w;
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some(id.as_str()))
                .unwrap();
            assert_eq!(node.numeric_value(), Some(value));
            assert!(node.description().unwrap().contains(help));
        }
        let span = |rt: &Runtime<Studio>| crop_frames(rt.state.cloud_model(&key).unwrap()).unwrap();
        rt.update(|_, tx| tx.focus(format!("{prefix}-handle-crop-start"), true));
        rt.frame(0.016);
        press(&mut rt, Key::PageUp, false);
        assert_eq!(span(&rt), (1., frames - 1.));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("1 fr"))
        );
        rt.update(|_, tx| tx.focus(format!("{prefix}-handle-crop-end"), true));
        rt.frame(0.016);
        press(&mut rt, Key::Home, false);
        assert_eq!(span(&rt), (1., 2.));
        let revision = rt.state.cloud_model(&key).unwrap().data_revision;
        press(&mut rt, Key::PageDown, false);
        assert_eq!(rt.state.cloud_model(&key).unwrap().data_revision, revision);
        press(&mut rt, Key::End, false);
        assert_eq!(span(&rt), (1., frames - 1.));
        rt.update(|_, tx| tx.focus(format!("{prefix}-handle-spray"), true));
        rt.frame(0.016);
        press(&mut rt, Key::Right, true);
        assert_eq!(rt.state.cloud_model(&key).unwrap().spray, 1. / 4096.);
        // Retire without rebuilding. The key goes to the old mounted callback.
        grain_panel::interrupt(&mut rt.state);
        let retired = rt.state.cloud_model(&key).unwrap().clone();
        press(&mut rt, Key::Right, false);
        assert_eq!(rt.state.cloud_model(&key), Some(&retired));
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
        Ok(())
    }

    #[test]
    fn mounted_compact_grain_wave_keeps_fine_position_and_discards_interrupted_drag()
    -> anyhow::Result<()> {
        let (mut rt, key) = load_clip(560., 460.)?;
        let surface = format!("wui-cloud-{key}-surface");
        let [x, y, w, h] = rt.presented(&surface).unwrap().0;
        assert_eq!((w, h), (280., 110.));
        assert!(rt.find(&format!("wui-cloud-{key}-handles")).is_none());
        rt.update(|_, tx| tx.focus(surface.as_str(), true));
        rt.frame(0.016);
        press(&mut rt, Key::Left, true);
        let position = rt.state.cloud_model(&key).unwrap().position;
        assert_eq!(position, 0.5 - 1. / 4096.);
        rt.pointer_down(x + w * 0.25, y + h * 0.5);
        rt.frame(0.016);
        assert!(rt.state.cloud_ui().drag.is_some());
        grain_panel::interrupt(&mut rt.state);
        rt.pointer_up(x + w * 0.75, y + h * 0.5);
        rt.frame(0.016);
        assert_eq!(rt.state.cloud_model(&key).unwrap().position, position);
        assert!(rt.state.cloud_ui().drag.is_none());
        Ok(())
    }
}
