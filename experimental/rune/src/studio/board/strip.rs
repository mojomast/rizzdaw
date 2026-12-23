//! Horizontal workspace inserts. Values are document settings, never meters.

use std::sync::Arc;

use rizz_core::edit::DeviceTarget;
use rizz_core::params::{ParamDesc, ParamUnit};
use rizz_core::{BuiltinKind, DeviceKind, DeviceSlot};
use rizz_engine::mix::v2;
use rizzdaw_rune::design::{LABEL, Tokens};
use rune::{El, TextStyle, el, text};

use super::super::fx::{button, pedal_colors};
use super::{Metrics, Strip, Studio, destination, insert, rail, toggle_enabled, wire_node};

const SMALL: TextStyle = TextStyle::new(11., 550.).lh(14.);
const INDEX: TextStyle = TextStyle::new(11., 650.).mono().lh(14.);

impl Strip {
    fn workspace(w: f32, h: f32, len: usize) -> Self {
        let caption_h = if h < 88. { 18. } else { 28. };
        let strip_h = (h - caption_h).max(1.);
        // Reduce the runs first. Keep the type readable even when the dock
        // is so shallow that only order, name and bypass fit on the card.
        let compact = w < 480.;
        let gap = if compact { 16. } else { 24. };
        let m = Metrics {
            node_w: if compact { 104. } else { 136. },
            node_h: (strip_h - 12.).clamp(1., 76.),
            gap,
            // Keep the end labels clear of the adjacent insertion arrows.
            pad: 36.,
            run_in: gap,
            run_out: gap,
            ..Metrics::for_strip(strip_h)
        };
        let viewport = (w - 2.).max(1.);
        Self {
            w,
            caption_h,
            strip_h,
            content_w: if len == 0 {
                viewport
            } else {
                viewport.max(m.content_width(len))
            },
            node_y: (strip_h - m.node_h) * 0.5,
            m,
        }
    }
}

/// Prefer a routed detector over a parameter; two otherwise identical
/// compressors can have different sources. Resolve names from the current
/// document so a rename, disconnect or undo is reflected on the next frame.
fn summary(s: &Studio, slot: &DeviceSlot, patch: Option<&v2::Patch>) -> String {
    let DeviceKind::Builtin(kind) = slot.kind() else {
        return "External · read only".into();
    };
    if let Some(key) = patch.and_then(|p| p.device_keys.iter().find(|k| k.device == slot.id())) {
        return s
            .song
            .doc()
            .tracks()
            .iter()
            .enumerate()
            .find(|(_, track)| track.id() == key.source)
            .map_or_else(
                || "Key unavailable".into(),
                |(i, track)| format!("Key {:02} · {}", i + 1, track.name()),
            );
    }

    let params = rizz_dsp::builtin_params(*kind);
    let raw = s.song.ctl.extensions().params.get(&slot.id());
    let value = |desc: &ParamDesc| {
        (!raw.is_some_and(|map| map.contains_key(desc.key)))
            .then(|| desc.clamp(slot.params().get(desc.key).unwrap_or(desc.default)))
    };
    use BuiltinKind::*;
    let (key, label) = match kind {
        GainPan => ("gain_db", "Gain"),
        Filter | DeEsser => ("freq_hz", "Freq"),
        Compressor | Gate => ("threshold_db", "Thresh"),
        Equalizer => {
            let mut count = 0;
            for desc in params.iter().filter(|d| d.key.ends_with("_enabled")) {
                let Some(on) = value(desc) else {
                    return "Read only".into();
                };
                count += usize::from(on > 0.);
            }
            return format!("{count} {} on", if count == 1 { "band" } else { "bands" });
        }
        Reverb => ("decay_ms", "Decay"),
        Delay => match params
            .iter()
            .find(|desc| desc.key == "sync")
            .and_then(value)
        {
            Some(0.) => ("time_ms", "Time"),
            Some(_) => ("division", "Sync"),
            None => return "Read only".into(),
        },
        Chorus | Flanger | Phaser => ("rate_hz", "Rate"),
        Saturation | Distortion | Shaper => ("drive_db", "Drive"),
        Multiband => ("low_hz", "Split"),
        Limiter => ("ceiling_db", "Ceil"),
        Imager => ("width", "Width"),
        Pump | Squash => ("depth", "Depth"),
        Crush => ("bits", "Bits"),
        AutoFilter => ("cutoff_hz", "Cutoff"),
        FreqShift => ("shift_hz", "Shift"),
        Transient => ("attack_db", "Attack"),
        Formant => ("mode", "Mode"),
    };
    let Some(desc) = params.iter().find(|desc| desc.key == key) else {
        return "Unavailable".into();
    };
    let Some(v) = value(desc) else {
        return "Read only".into();
    };
    let readout = match desc.unit {
        ParamUnit::Db => format!("{v:+.1} dB"),
        ParamUnit::Hz if v.abs() >= 1000. => format!("{:.2} kHz", v / 1000.),
        ParamUnit::Hz if v.abs() < 10. => format!("{v:.2} Hz"),
        ParamUnit::Hz => format!("{v:.0} Hz"),
        ParamUnit::Ms => format!("{v:.0} ms"),
        ParamUnit::Percent => format!("{v:.0}%"),
        _ => desc
            .choices
            .get(v as usize)
            .map_or_else(|| format!("{v}"), |name| name.replace('_', " ")),
    };
    format!("{label} {readout}")
}

fn empty(strip: &Strip, t: Tokens, target: DeviceTarget, locked: bool, hovering: bool) -> El {
    let w = (strip.content_w - 12.).max(1.);
    let h = (strip.strip_h - 8.).max(1.);
    let mut zone = el()
        .key("board-empty")
        .absolute(6., 4.)
        .size(w, h)
        .radius(t.control_radius)
        .fill(if hovering {
            t.accent.alpha(0.10)
        } else {
            t.background
        })
        .border(1., if hovering { t.accent } else { t.stroke });
    let hint = if locked {
        "Frozen track"
    } else if hovering {
        "Drop to insert"
    } else {
        "Drop a device here"
    };
    let actions = !locked && !hovering && w >= 124. && (h >= 58. || w >= 240.);
    let stacked = h >= 58.;
    let hint_w = if actions && !stacked { w - 114. } else { w };
    zone = zone.child(
        el().size(hint_w, 16.)
            .absolute(
                0.,
                (h - 16.) * 0.5 - if actions && stacked { 16. } else { 0. },
            )
            .center()
            .child(
                text(hint)
                    .key("board-empty-hint")
                    .font(SMALL)
                    .color(if hovering { t.accent } else { t.secondary })
                    .truncate(),
            ),
    );
    if actions {
        let choices = [
            BuiltinKind::Equalizer,
            BuiltinKind::Compressor,
            BuiltinKind::Delay,
        ];
        let count = if stacked && w >= 350. { 3 } else { 1 };
        let x = if stacked {
            (w - count as f32 * 112.) * 0.5
        } else {
            hint_w
        };
        let y = if stacked {
            h * 0.5 - 3.
        } else {
            (h - 24.) * 0.5
        };
        for (i, kind) in choices.into_iter().take(count).enumerate() {
            zone = zone.child(
                button(
                    t,
                    format!("board-add-{}", kind.type_str()),
                    &format!("+ {}", kind.label()),
                    106.,
                    false,
                    true,
                    move |s| insert(s, target, 0, kind),
                )
                .h(24.)
                .absolute(x + i as f32 * 112., y),
            );
        }
    }
    zone
}

fn caption(
    s: &Studio,
    slots: &[Arc<DeviceSlot>],
    selected: usize,
    locked: bool,
    chosen: Option<usize>,
) -> String {
    if locked {
        return "Frozen · read only".into();
    }
    if let Some(gap) = s.fx.insertion.or(chosen).filter(|gap| *gap <= slots.len()) {
        let moving = if chosen.is_some() {
            s.fx.device
        } else {
            s.fx.dragging
        };
        if let Some(i) = slots.iter().position(|slot| Some(slot.id()) == moving) {
            let pos = destination(i, gap);
            return if pos == i {
                format!("Keep {:02}", i + 1)
            } else {
                format!("Move {:02} → {:02}", i + 1, pos + 1)
            };
        }
        return format!("Insert at {:02}", gap + 1);
    }
    if slots.is_empty() {
        return "Empty".into();
    }
    format!("{:02} / {:02}", selected + 1, slots.len())
}

pub fn view(
    s: &Studio,
    t: Tokens,
    target: DeviceTarget,
    slots: &[Arc<DeviceSlot>],
    locked: bool,
    w: f32,
    h: f32,
) -> El {
    let len = slots.len();
    let strip = Strip::workspace(w, h, len);
    let m = strip.m;
    // Match the inspector's fallback after a chain change or a history edit.
    let selected = slots
        .iter()
        .position(|slot| Some(slot.id()) == s.fx.device)
        .unwrap_or(0);
    let patch = match target {
        DeviceTarget::Track(id) if len > 0 => s
            .song
            .doc()
            .track(id)
            .and_then(|track| v2::Patch::read(track).ok()),
        _ => None,
    };
    let mut content = el()
        .key("fx-board-content")
        .size(strip.content_w, strip.strip_h);
    let y = strip.node_y;
    let hovering = !locked && s.fx.insertion.is_some();
    let chosen = rail::chosen_gap(s, target, locked);
    if len == 0 {
        content = content.child(empty(&strip, t, target, locked, hovering));
    } else {
        let mid = strip.strip_h * 0.5;
        for (x, name) in [(0., "IN"), (m.content_width(len) - m.pad, "OUT")] {
            content = content.child(
                el().size(m.pad - 8., 16.)
                    .absolute(x + 4., mid - 8.)
                    .center()
                    .a11y_hidden()
                    .child(text(name).font(SMALL).color(t.secondary)),
            );
        }
        for gap in 0..=len {
            let mut stop = el()
                .key(format!("wui-rack-board-gap-{gap}"))
                .size(m.gap, 16.)
                .absolute(m.gap_x(gap) - m.gap * 0.5, mid - 8.)
                .center()
                .a11y_hidden();
            if s.fx.insertion.or(chosen) != Some(gap) {
                stop = stop.child(text("→").font(LABEL).color(t.secondary));
            }
            content = content.child(stop);
        }
    }
    for (i, slot) in slots.iter().enumerate() {
        let x = m.x0() + i as f32 * m.stride();
        let id = slot.id();
        let enabled = slot.enabled();
        let active = i == selected;
        let (name, accent, editable) = match slot.kind() {
            DeviceKind::Builtin(kind) => (kind.label(), pedal_colors(*kind).accent, !locked),
            DeviceKind::Clap { plugin_name, .. } => (
                if plugin_name.is_empty() {
                    "External"
                } else {
                    plugin_name.as_str()
                },
                t.secondary,
                false,
            ),
        };
        let detail = summary(s, slot, patch.as_ref());
        let status = if enabled { "enabled" } else { "bypassed" };
        let label = format!(
            "{name}, insert {} of {len}, {status}{}, {detail}",
            i + 1,
            if active { ", selected" } else { "" }
        );
        let tone = if enabled { accent } else { t.secondary };
        let tight = m.node_h < 68.;
        let show_detail = m.node_h >= 56.;
        let badge_h = if tight { 16. } else { 21. };
        let top = if tight { 2. } else { 5. };
        let name_y = if show_detail {
            (m.node_h - 14.) * 0.5
        } else {
            m.node_h - 17.
        };
        let mut face = el()
            .key(format!("board-node-{id}"))
            .role("button")
            .label(label.clone())
            .help(if editable {
                format!(
                    "{label}. Drag to reorder, right-click for options. {}",
                    rail::HELP
                )
            } else {
                format!("{label}. Read only.")
            })
            .size(m.node_w, m.node_h)
            .absolute(x, y)
            .radius(t.control_radius)
            .fill(if enabled {
                t.raised.mix(accent, 0.035)
            } else {
                t.background
            })
            .border(
                if active { 2. } else { 1. },
                if active { t.accent } else { t.stroke },
            )
            .hover_border(if active { t.accent } else { t.secondary })
            .child(
                el().size(28., badge_h)
                    .absolute(6., top)
                    .center()
                    .radius(4.)
                    .fill(if active { t.accent } else { t.background })
                    .a11y_hidden()
                    .child(text(format!("{:02}", i + 1)).font(INDEX).color(if active {
                        t.background
                    } else {
                        tone
                    })),
            )
            .child(
                text(name.to_owned())
                    .font(if tight { SMALL } else { LABEL })
                    .color(if enabled { t.text } else { t.secondary })
                    .max_w(m.node_w - 16.)
                    .truncate()
                    .absolute(8., name_y)
                    .a11y_hidden(),
            );
        if show_detail {
            face = face.child(
                text(detail)
                    .key(format!("board-summary-{id}"))
                    .font(SMALL)
                    .color(tone)
                    .max_w(m.node_w - 16.)
                    .truncate()
                    .absolute(8., m.node_h - if tight { 17. } else { 20. })
                    .a11y_hidden(),
            );
        }
        if editable && len > 1 {
            face = rail::keys(face, s, target, id, false);
        }
        content = content.child(wire_node(
            face,
            s,
            t,
            target,
            slot,
            locked,
            [x, y, strip.caption_h],
            i + 1 == len,
        ));

        // A sibling button rather than a nested drag source: toggling a
        // different device leaves the inspected device and EQ band alone.
        let action = if enabled { "Bypass" } else { "Enable" };
        let mut badge = el()
            .key(format!("board-toggle-{id}"))
            .role("button")
            .label(format!("{action} {name}, insert {}", i + 1))
            .a11y_value(status.to_owned())
            .size(40., badge_h)
            .absolute(x + m.node_w - 46., y + top)
            .radius(5.)
            .center()
            .fill(if enabled { t.background } else { t.warning })
            .child(
                text(if enabled { "ON" } else { "OFF" })
                    .key(format!(
                        "board-node-{}-{id}",
                        if enabled { "on" } else { "off" }
                    ))
                    .font(INDEX)
                    .color(if enabled { tone } else { t.background })
                    .a11y_hidden(),
            );
        if editable {
            let binding = rail::Binding::new(s, target);
            badge = badge
                .focusable(true)
                .focus_ring(2., 1., t.text)
                .hover_border(t.text)
                .border(1., tone.alpha(0.5))
                .help(format!("{action} {name}"))
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                    if !binding.current(s, target, locked) {
                        return;
                    }
                    toggle_enabled(s, target, id);
                    tx.instant();
                });
        } else {
            badge = badge
                .label(format!("{name}, {status}, read only"))
                .disabled(true);
        }
        content = content.child(badge);
        if s.fx.dragging == Some(id) {
            content = content.child(
                el().size(m.node_w, m.node_h)
                    .absolute(x, y)
                    .radius(t.control_radius)
                    .fill(t.background.alpha(0.56))
                    .a11y_hidden(),
            );
        }
    }

    let panel = header(s, t, &strip, slots, selected, locked, target);
    panel.child(strip.mount(content, s, t, target, slots, locked))
}

fn header(
    s: &Studio,
    t: Tokens,
    strip: &Strip,
    slots: &[Arc<DeviceSlot>],
    selected: usize,
    locked: bool,
    target: DeviceTarget,
) -> El {
    let w = strip.w;
    let chosen = rail::chosen_gap(s, target, locked);
    let hovering = !locked && s.fx.insertion.or(chosen).is_some();
    let status = caption(s, slots, selected, locked, chosen);
    let title = if w < 280. { "CHAIN" } else { "SIGNAL CHAIN" };
    let mut panel = el()
        .key("fx-board")
        .role("group")
        .label("Signal chain")
        .size(w, strip.caption_h + strip.strip_h)
        .fill(t.panel)
        .radius(t.panel_radius);
    let nav = slots.len() > 1 && strip.content_w > w - 2. && strip.caption_h >= 26. && w >= 216.;
    let status_w = if w < 280. { 96. } else { 108. };
    let status_x = w - status_w - if nav { 60. } else { 4. };
    let movable =
        !locked && slots.len() > 1 && matches!(slots[selected].kind(), DeviceKind::Builtin(_));
    let show_title = !movable || status_x >= 196.;
    if show_title {
        panel = panel.child(
            text(title)
                .font(SMALL)
                .color(t.secondary)
                .absolute(10., (strip.caption_h - 14.) * 0.5),
        );
    }
    if movable {
        let x = if show_title { 104. } else { 5. };
        let label = chosen.map_or_else(|| "Move ↔".to_owned(), |gap| format!("Gap {:02}", gap + 1));
        let control = el()
            .key(rail::CHOOSER)
            .role("button")
            .focusable(true)
            .label(format!("Move insert {}. {}", selected + 1, rail::HELP))
            .a11y_value(format!("{label}, {status}"))
            .help(rail::HELP)
            .focus_ring(2., 1., t.text)
            .absolute(x, 2.)
            .size((status_x - x - 4.).clamp(1., 82.), strip.caption_h - 4.)
            .center()
            .radius(4.)
            .hover_border(t.accent)
            .fill(t.raised)
            .child(text(label).font(SMALL).color(t.accent).truncate());
        panel = panel.child(rail::keys(control, s, target, slots[selected].id(), true));
        if status_x >= 466. {
            panel = panel.child(
                text("← →  Gap     Enter  Move     Esc  Cancel")
                    .font(SMALL)
                    .color(t.secondary)
                    .absolute(202., (strip.caption_h - 14.) * 0.5),
            );
        }
    }
    panel = panel.child(
        el().key("board-position")
            .label(status.clone())
            .size(status_w, strip.caption_h)
            .center()
            .absolute(status_x, 0.)
            .child(
                text(status)
                    .font(SMALL)
                    .color(if hovering { t.accent } else { t.secondary })
                    .truncate(),
            ),
    );
    if nav {
        for (key, glyph, label, x, index) in [
            (
                "board-prev",
                "‹",
                "Previous device",
                w - 56.,
                selected.checked_sub(1),
            ),
            (
                "board-next",
                "›",
                "Next device",
                w - 30.,
                Some(selected + 1),
            ),
        ] {
            let dest = index.and_then(|i| slots.get(i)).map(|slot| slot.id());
            panel = panel.child(
                button(t, key, glyph, 23., false, dest.is_some(), move |s| {
                    s.fx.select(dest)
                })
                .label(label)
                .help(label)
                .h(22.)
                .absolute(x, 3.),
            );
        }
    }
    panel
}
