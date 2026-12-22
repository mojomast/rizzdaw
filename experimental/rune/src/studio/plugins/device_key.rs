//! A Devices-side draft. Browsing a source or tap never edits the routing graph.
use super::{Palette, Studio};
use rizz_core::{
    DeviceId, DeviceKind, DeviceSlot, PluginInstanceId, ProjectId, TrackId, edit::DeviceTarget,
};
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use rune::{El, el};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    session: ProjectId,
    revision: u64,
    owner: TrackId,
    device: DeviceId,
    instance: PluginInstanceId,
    channels: Option<usize>,
}

#[derive(Default)]
pub(super) struct State {
    draft: Option<(Target, DeviceKey)>,
}

impl Target {
    fn resolve(s: &Studio, slot: &DeviceSlot) -> Option<Self> {
        let DeviceKind::Clap {
            plugin_id,
            instance,
            ..
        } = slot.kind()
        else {
            return None;
        };
        let ctl = &s.song.ctl;
        // A scan alone cannot establish that the running insert has a key bus.
        let channels = ctl
            .effect_key_width(*instance)
            .filter(|&n| matches!(n, 1 | 2));
        let device = slot.id();
        let owner = s.song.doc().tracks().iter().find(|t| {
            t.devices().iter().any(|d| {
                d.id() == device
                    && matches!(d.kind(), DeviceKind::Clap { instance: id, plugin_id: name, .. }
                        if id == instance && name == plugin_id)
            })
        })?;
        Some(Self {
            session: s.session_id,
            revision: ctl.document_revision(),
            owner: owner.id(),
            device,
            instance: *instance,
            channels,
        })
    }

    fn current(self, s: &Studio) -> bool {
        if s.welcome.is_some()
            || s.prompt.is_some()
            || s.project_path.active()
            || s.page == crate::Page::Plugins
        {
            return false;
        }
        matches!(crate::fx::external_selection(s), Some((DeviceTarget::Track(owner), slot, false))
            if owner == self.owner && Self::resolve(s, slot) == Some(self))
    }

    fn stage(self, s: &mut Studio, key: DeviceKey) {
        if self.current(s) {
            s.plugins.device_key.draft = Some((self, key));
        }
    }

    fn commit(self, s: &mut Studio, source: Option<TrackId>, tap: Tap) {
        if !self.current(s) {
            return;
        }
        s.run(|ctl| {
            ctl.set_effect_key(
                self.revision,
                self.owner,
                self.device,
                self.instance,
                source,
                tap,
            )
        });
    }
}

fn tap_name(tap: Tap) -> &'static str {
    match tap {
        Tap::PreFader => "Pre",
        Tap::PostFader => "Post",
    }
}

// Bus width only describes topology. It cannot confirm what the plugin
// detects, or that a saved route (rather than the draft) has a signal.
fn key_status(
    saved: Option<DeviceKey>,
    channels: Option<usize>,
    enabled: bool,
    source_name: impl FnOnce(DeviceKey) -> String,
) -> Option<String> {
    let width = match channels {
        Some(1) => "Mono",
        Some(2) => "Stereo",
        _ if saved.is_some() => "Input unavailable",
        _ => return None,
    };
    Some(match saved {
        None => format!("Key off · {width}"),
        Some(key) => {
            let detector = if enabled {
                "Detector unknown"
            } else {
                "Bypassed"
            };
            format!(
                "Assigned · {} · {} · {width} · {detector} · Level unavailable",
                tap_name(key.tap),
                source_name(key)
            )
        }
    })
}

pub(crate) fn view(s: &Studio, slot: &DeviceSlot, locked: bool, w: f32) -> Option<El> {
    if !w.is_finite() || w < 310. || s.page == crate::Page::Plugins {
        return None;
    }
    let target = Target::resolve(s, slot)?;
    let doc = s.song.doc();
    let owner = doc.track(target.owner)?;
    let saved = Patch::read(owner)
        .ok()?
        .device_keys
        .into_iter()
        .find(|k| k.device == target.device);
    let sources: Vec<_> = doc
        .tracks()
        .iter()
        .filter(|t| t.id() != target.owner)
        .map(|t| t.id())
        .collect();
    let draft = s.plugins.device_key.draft.filter(|(t, _)| *t == target);
    let choice = draft.map(|(_, key)| key).or(saved);
    let index = choice.and_then(|key| sources.iter().position(|id| *id == key.source));
    let tap = choice.map_or(Tap::PostFader, |k| k.tap);
    let candidate = sources.get(index.unwrap_or(0)).map(|&source| DeviceKey {
        device: target.device,
        source,
        tap,
    });
    let source_name = |key: DeviceKey| {
        doc.tracks()
            .iter()
            .enumerate()
            .find(|(_, t)| t.id() == key.source)
            .map_or_else(
                || "Missing source".into(),
                |(i, t)| format!("{:02} {}", i + 1, t.name()),
            )
    };
    let status = key_status(saved, target.channels, slot.enabled(), source_name)?;
    let p = Palette::new(s.style, w, 34., 1.);
    let id = format!(
        "plugin-key-{}-{}-{}-{}",
        target.session, target.instance, target.device, target.revision
    );
    let mut strip = el()
        .key(id.clone())
        .role("group")
        .label(format!("{} sidechain · {status}", owner.name()))
        .size(w, 34.);
    if locked || rizz_engine::freeze::is_frozen(owner) || (saved.is_none() && sources.is_empty()) {
        let message = if sources.is_empty() && saved.is_none() {
            format!("{status} · Add another track for a sidechain source")
        } else {
            status
        };
        return Some(
            strip.child(
                p.label(&message, 12., 550., p.dim)
                    .w(w)
                    .truncate()
                    .help(message)
                    .absolute(0., 8.),
            ),
        );
    }

    // An offline or changed module cannot confirm the previous topology.
    // Keep its saved routing visible and allow repair without loading code.
    if target.channels.is_none() || !slot.enabled() {
        let key = saved?;
        return Some(
            strip
                .child(
                    p.label(&status, 12., 550., p.dim)
                        .w(w - 86.)
                        .truncate()
                        .help(status)
                        .absolute(0., 8.),
                )
                .child(
                    p.control(
                        &format!("{id}-disconnect"),
                        "Remove",
                        76.,
                        false,
                        move |s| {
                            target.commit(s, None, key.tap);
                        },
                    )
                    .label("Remove saved sidechain route")
                    .press_on_return()
                    .absolute(w - 76., 3.),
                ),
        );
    }

    let (remove, remove_face) = if w >= 380. {
        (64., "Remove")
    } else {
        (28., "×")
    };
    let x = w - remove - 184.;
    let label = candidate.map_or_else(
        || "No source".into(),
        |key| {
            let name = source_name(key);
            if Some(key) == saved {
                name
            } else {
                format!("Pick: {name}")
            }
        },
    );
    strip = strip
        .child(
            p.label(&status, 11., 600., p.dim)
                .w(x - 4.)
                .truncate()
                .help(status.clone())
                .absolute(0., 0.),
        )
        .child(
            p.label(&label, 12., 650., p.accent)
                .w(x - 4.)
                .truncate()
                .help(label.clone())
                .absolute(0., 15.),
        );
    let editable = candidate.is_some();
    for (next, face, action, offset) in [(false, "‹", "Previous", 0.), (true, "›", "Next", 32.)]
    {
        let step = candidate.map(|mut key| {
            let i = index.unwrap_or(0);
            let delta = if next { 1 } else { sources.len() - 1 };
            key.source = sources[(i + delta) % sources.len()];
            key
        });
        strip = strip.child(
            p.control(&format!("{id}-{action}"), face, 28., false, move |s| {
                if let Some(key) = step {
                    target.stage(s, key);
                }
            })
            .label(format!("{action} sidechain source · {label}"))
            .press_on_return()
            .disabled(sources.len() < 2)
            .absolute(x + offset, 3.),
        );
    }
    let other = match tap {
        Tap::PreFader => Tap::PostFader,
        Tap::PostFader => Tap::PreFader,
    };
    Some(
        strip
            .child(
                p.control(
                    &format!("{id}-tap"),
                    tap_name(tap),
                    44.,
                    tap == Tap::PreFader,
                    move |s| {
                        if let Some(key) = candidate {
                            target.stage(s, DeviceKey { tap: other, ..key });
                        }
                    },
                )
                .label(format!(
                    "{}-fader · choose {}-fader",
                    tap_name(tap),
                    tap_name(other)
                ))
                .help("Pre takes the key before the fader and mute. Post follows both. Choose Connect to apply.")
                .press_on_return()
                .disabled(!editable)
                .absolute(x + 64., 3.),
            )
            .child(
                p.control(
                    &format!("{id}-connect"),
                    "Connect",
                    64.,
                    editable && candidate != saved,
                    move |s| {
                        if let Some(key) = candidate
                            && Some(key) != saved
                            && s.plugins.device_key.draft.filter(|(t, _)| *t == target) == draft
                        {
                            target.commit(s, Some(key.source), key.tap);
                        }
                    },
                )
                .label(format!(
                    "Connect {label} · {}-fader to {}",
                    tap_name(tap),
                    owner.name()
                ))
                .press_on_return()
                .disabled(!editable || candidate == saved)
                .absolute(x + 112., 3.),
            )
            .child(
                p.control(
                    &format!("{id}-remove"),
                    remove_face,
                    remove,
                    false,
                    move |s| {
                        if let Some(key) = saved {
                            target.commit(s, None, key.tap);
                        }
                    },
                )
                .label(format!("Remove sidechain · {status}"))
                .help("Remove the connected sidechain")
                .press_on_return()
                .disabled(saved.is_none())
                .absolute(w - remove, 3.),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_key_width_does_not_imply_detector_or_level() {
        let saved = DeviceKey {
            device: DeviceId::new(),
            source: TrackId::new(),
            tap: Tap::PreFader,
        };
        let name = |key: DeviceKey| {
            assert_eq!(key, saved);
            "01 Kick".to_owned()
        };
        let mono = key_status(Some(saved), Some(1), true, name).unwrap();
        assert!(mono.contains("Assigned · Pre · 01 Kick · Mono"));
        assert!(mono.contains("Detector unknown · Level unavailable"));
        let offline = key_status(Some(saved), None, false, name).unwrap();
        assert!(offline.contains("01 Kick · Input unavailable · Bypassed"));
        assert!(key_status(None, None, true, name).is_none());
    }
}
