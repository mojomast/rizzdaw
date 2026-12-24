//! Append one available effect to the channel named in the picker. The
//! mixer cursor can differ from both Arrange selection and the Devices rack.
use super::*;
use precision::Binding;
use rizz_core::{BuiltinKind, edit::DeviceTarget};

const OPEN: &str = "mix-add-insert";

fn destination(s: &Studio, binding: Binding) -> Result<TrackId, &'static str> {
    let MixerStrip::Track(id) = binding.strip else {
        return Err("Select a mixer channel");
    };
    let ctl = &s.song.ctl;
    if !binding.current(s) {
        return Err("Mixer changed · choose the insert again");
    }
    if ctl.extensions().newer_schema.is_some()
        || ctl.track_locked(id).unwrap_or(true)
        || s.song
            .doc()
            .track(id)
            .is_none_or(|tr| rizz_engine::freeze::is_frozen(tr))
    {
        return Err("Select an editable, unfrozen channel");
    }
    if s.lost {
        return Err("Restore audio before adding an insert");
    }
    if group::busy(s)
        || ctl.undo_stack().in_gesture()
        || ctl.plugin_changes_pending()
        || s.record.active()
        || s.midiin.active()
        || crate::forge::pending(s)
        || crate::forge::editing(s)
        || s.forge.replace.is_some()
    {
        return Err("Finish the active edit or recording first");
    }
    #[cfg(feature = "manifold-experimental")]
    if crate::native_part::discovery::busy(s) || crate::grain_panel::print_pending(s) {
        return Err("Finish the draft or print first");
    }
    Ok(id)
}

pub(super) fn trigger(s: &Studio, track: &Track, t: Tokens) -> El {
    let binding = Binding::for_strip(s, MixerStrip::Track(track.id()));
    route_action(
        OPEN.into(),
        format!("Add insert to {}", track.name()),
        "+ Insert",
        [76., 24.],
        format!(
            "Choose a built-in or scanned effect for {} · I in Mixer",
            track.name()
        ),
        t,
    )
    .focusable(false)
    .press_on_return()
    .on_press(move |s: &mut Studio, tx: &mut Tx| {
        tx.focus("mix-bank", false);
        open(s, binding, tx);
    })
}

pub(super) fn open(s: &mut Studio, binding: Binding, tx: &mut Tx) {
    match destination(s, binding) {
        Ok(_) => open_routing_popup(s, RoutingPopup::Insert(binding), tx),
        Err(reason) => s.notice = reason.into(),
    }
}

enum Choice {
    Builtin(BuiltinKind),
    External {
        plugin: String,
        name: String,
        key: rizz_plugin::FileKey,
    },
}

fn append(s: &mut Studio, binding: Binding, choice: &Choice, tx: &mut Tx) {
    if s.mix.popup != Some(RoutingPopup::Insert(binding)) {
        return;
    }
    close_routing_popup(s, tx, true);
    let id = match destination(s, binding) {
        Ok(id) => id,
        Err(reason) => {
            s.notice = reason.into();
            return;
        }
    };
    let Some(track) = s.song.doc().track(id) else {
        return;
    };
    let index = track.devices().len();
    let notice = format!(
        "{} added to {} · edit in Devices",
        match choice {
            Choice::Builtin(kind) => kind.label(),
            Choice::External { name, .. } => name.as_str(),
        },
        track.name()
    );
    s.run(|ctl| match choice {
        Choice::Builtin(kind) => ctl
            .insert_builtin(DeviceTarget::Track(id), index, *kind)
            .map(drop),
        Choice::External { plugin, key, .. } => {
            let cache = ctl.plugin_cache();
            crate::plugins::same_scan(cache, Some(key), plugin)?;
            anyhow::ensure!(
                crate::plugins::manager::effects(cache)
                    .any(|d| d.id == *plugin && d.path == key.path),
                "Effect changed · choose again"
            );
            ctl.add_effect(DeviceTarget::Track(id), plugin).map(drop)
        }
    });
    if s.notice.is_empty() {
        s.notice = notice;
    }
}

pub(super) fn popup(s: &Studio, binding: Binding, w: f32, h: f32, t: Tokens) -> El {
    let MixerStrip::Track(id) = binding.strip else {
        return el();
    };
    let name = s
        .song
        .doc()
        .track(id)
        .map_or("Missing channel", |tr| tr.name());
    let title = format!("Insert · {name}");
    let mut rows = el();
    let mut y = 0.;
    for kind in rizz_dsp::available_builtins() {
        let key = kind.type_str().trim_start_matches("builtin.");
        rows = rows.child(
            route_action(
                format!("mix-insert-{key}"),
                format!("Add {} to {name}", kind.label()),
                kind.label(),
                [212., 26.],
                format!("Append {} to {name}", kind.label()),
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                append(s, binding, &Choice::Builtin(kind), tx)
            })
            .absolute(0., y),
        );
        y += 28.;
    }
    let cache = s.song.ctl.plugin_cache();
    let keys: HashMap<_, _> = cache
        .entries
        .iter()
        .map(|e| (&e.key.path, &e.key))
        .collect();
    let mut header = 32.;
    for d in crate::plugins::manager::effects(cache) {
        let Some(&key) = keys.get(&d.path) else {
            continue;
        };
        header = 52.;
        let choice = Choice::External {
            plugin: d.id.clone(),
            name: d.name.clone(),
            key: key.clone(),
        };
        let format = if d.id.starts_with("vst3:") {
            "VST3"
        } else {
            "CLAP"
        };
        let help = format!(
            "Insert {} on {name} · {format} · {} · runs native code this session. Trust the project and module first.",
            d.name,
            d.path.display()
        );
        let caption = text(format!("Insert {format} · {}", d.name))
            .font(LABEL)
            .color(t.text)
            .w(202.)
            .truncate_fade();
        rows = rows.child(
            route_button(
                format!("mix-external-{}-{key:?}", d.id),
                help.clone(),
                caption,
                false,
                [212., 26.],
                help,
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| append(s, binding, &choice, tx))
            .absolute(0., y),
        );
        y += 28.;
    }
    // The I shortcut also works when the title row gives way to meters.
    let visible = y.min((h - header - 22.).clamp(28., 252.));
    let height = header + 10. + visible;
    let mut frame = popup_frame(232., height, title.clone(), t)
        .absolute(((w - 232.) * 0.5).max(0.), ((h - height) * 0.5).max(0.))
        .child(
            text(title.clone())
                .font(LABEL)
                .color(t.text)
                .w(212.)
                .truncate_fade()
                .help_when_truncated(title)
                .absolute(10., 8.),
        );
    if header > 32. {
        frame = frame.child(
            text("External FX run native code")
                .font(CAPTION)
                .color(t.text)
                .absolute(10., 29.),
        );
    }
    frame.child(
        popup_row_scroll("mix-insert-scroll".into(), 212., visible, y, rows).absolute(10., header),
    )
}
