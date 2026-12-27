//! Resizable verified-source view. Keep the shared cloud reducer, crop
//! transforms and keyboard handles; only the drawing area follows the split.
use super::{
    BODY, CAPTION, CloudAction, CloudHost, CloudModel, CloudTarget, Studio, Tokens, cloud, editor,
    frames::{Edge, Span},
};
use crate::design::LABEL;
use rune::{El, Key, Phase, Shape, canvas, el, text};

pub(super) fn time(frames: u64, rate: u32) -> String {
    if rate == 0 {
        return "—".into();
    }
    // Keep round times short, but let a one-frame keypress register even
    // at 192 kHz. Round only after converting the native frame count.
    let us = (frames as f64 * 1_000_000. / f64::from(rate)).round() as u64;
    if us >= 1_000_000 {
        let digits = if us.is_multiple_of(1000) { 3 } else { 6 };
        format!("{:.digits$} s", us as f64 / 1_000_000.)
    } else {
        let digits = if us.is_multiple_of(100) { 1 } else { 3 };
        format!("{:.digits$} ms", us as f64 / 1000.)
    }
}

fn ruler(
    mut face: El,
    m: &CloudModel,
    rate: u32,
    t: Tokens,
    w: f32,
    h: f32,
    active: Option<Edge>,
) -> El {
    // The supplied preview already contains the quantized crop. Its origin
    // is the verified clip window, even for a nonzero media offset.
    let window = Span {
        start: 0,
        end: m.frame_count,
    };
    if rate != 0
        && !m.peaks.is_empty()
        && let Some(span) = window.from_cloud(m.crop_start, m.crop_end)
    {
        let start = time(span.start, rate);
        let end = time(span.end, rate);
        let duration = time(span.frames(), rate);
        face = face.a11y_value(format!(
            "Start {start}, end {end} exclusive, duration {duration}"
        ));
        if let Some(edge) = active {
            // Fixed columns stay readable when the handles almost coincide.
            let width = w / 3.;
            for (i, (key, label, selected)) in [
                (
                    "grain-wave-time-start",
                    format!("Start  {start}"),
                    edge == Edge::Start,
                ),
                (
                    "grain-wave-duration",
                    format!("Duration  {duration}"),
                    false,
                ),
                (
                    "grain-wave-time-end",
                    format!("End  {end}"),
                    edge == Edge::End,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                face = face.child(
                    el().size(width, 20.)
                        .center()
                        .absolute(i as f32 * width, h - 20.)
                        .fill(if selected {
                            t.accent.alpha(0.14)
                        } else {
                            t.background
                        })
                        .child(text(label).key(key).font(LABEL).color(if selected {
                            t.accent
                        } else {
                            t.text
                        })),
                );
            }
            return face;
        }
    }
    for i in 0..=4 {
        let x = (i as f32 * w / 4. - 42.).clamp(4., w - 88.);
        face = face.child(
            el().size(84., 16.).center().absolute(x, h - 18.).child(
                text(time((m.frame_count * i + 2) / 4, rate))
                    .font(CAPTION)
                    .color(t.secondary),
            ),
        );
    }
    face
}

fn hit(m: &CloudModel, x: f32, width: f32) -> CloudTarget {
    let start = (m.crop_start * width - x).abs();
    let end = (m.crop_end * width - x).abs();
    if start.min(end) > 8. {
        CloudTarget::Position
    } else if start <= end {
        CloudTarget::CropStart
    } else {
        CloudTarget::CropEnd
    }
}

fn value(m: &CloudModel, target: CloudTarget) -> f32 {
    match target {
        CloudTarget::CropStart => m.crop_start,
        CloudTarget::CropEnd => m.crop_end,
        CloudTarget::Position => m.position,
        CloudTarget::Spray => m.spray,
    }
}

// On a parameter strip x is the parameter itself. On the waveform x is
// always relative to the verified window, including during a crop preview.
fn bind(face: El, id: String, m: &CloudModel, width: f32, strip: Option<CloudTarget>) -> El {
    let cloud = m.key.clone();
    let keyboard = cloud.clone();
    let revision = m.data_revision;
    face.key(id.clone())
        .focusable(true)
        .instant_changes()
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            let Some(m) = s
                .cloud_model(&keyboard)
                .filter(|m| m.data_revision == revision)
            else {
                return false;
            };
            let step = if ev.mods.shift {
                1. / 4096.
            } else if strip.is_some() {
                0.01
            } else {
                1. / 256.
            };
            let frame = if ev.mods.shift {
                step
            } else {
                1. / m.frame_count as f32
            };
            let target = strip.unwrap_or(CloudTarget::Position);
            let (target, delta) = match ev.key {
                Key::Escape => {
                    cloud::dispatch_cloud(
                        s,
                        CloudAction::Cancel {
                            cloud: keyboard.clone(),
                        },
                    );
                    tx.instant();
                    return true;
                }
                Key::Left => (target, -step),
                Key::Right => (target, step),
                Key::Down if strip.is_some() => (target, -step),
                Key::Up if strip.is_some() => (target, step),
                Key::PageUp => (strip.unwrap_or(CloudTarget::Spray), step),
                Key::PageDown => (strip.unwrap_or(CloudTarget::Spray), -step),
                Key::Text(ref ch) if strip.is_none() && ch == "[" => {
                    (CloudTarget::CropStart, frame)
                }
                Key::Text(ref ch) if strip.is_none() && ch == "]" => (CloudTarget::CropEnd, -frame),
                _ => return false,
            };
            if s.cloud_ui().drag.is_none() {
                cloud::dispatch_cloud(
                    s,
                    CloudAction::Nudge {
                        cloud: keyboard.clone(),
                        target,
                        delta,
                        revision,
                    },
                );
                tx.instant();
            }
            true
        })
        .on_drag(move |s: &mut Studio, d: &mut rune::Drag, tx| {
            if d.phase == Phase::Down {
                let Some(m) = s
                    .cloud_model(&cloud)
                    .filter(|m| m.data_revision == revision)
                else {
                    return;
                };
                if s.cloud_ui().drag.is_some() {
                    return;
                }
                let target = strip.unwrap_or_else(|| hit(m, d.x, width));
                let start_value = value(m, target);
                cloud::dispatch_cloud(
                    s,
                    CloudAction::Begin {
                        cloud: cloud.clone(),
                        target,
                        revision,
                        start_value,
                    },
                );
                // Rune carries this scratch value through rebuilds. A late
                // release must never commit a replacement drag.
                d.data = (s.cloud_ui().gesture_seq % (1 << 24)) as f32;
                tx.focus(id.clone(), false);
            }
            let Some(drag) = s.cloud_ui().drag.as_ref().filter(|drag| {
                drag.cloud == cloud
                    && drag.revision == revision
                    && (drag.gesture_id % (1 << 24)) as f32 == d.data
            }) else {
                return;
            };
            if d.cancelled() {
                cloud::dispatch_cloud(
                    s,
                    CloudAction::Cancel {
                        cloud: cloud.clone(),
                    },
                );
            } else {
                let x = (d.x / width).clamp(0., 1.);
                let next = if strip.is_none() && drag.target == CloudTarget::Position {
                    s.cloud_model(&cloud)
                        .and_then(|m| cloud::position_inverse(m, x))
                } else {
                    Some(x)
                };
                if let Some(value) = next {
                    cloud::dispatch_cloud(
                        s,
                        CloudAction::Update {
                            cloud: cloud.clone(),
                            value,
                        },
                    );
                }
                if d.phase == Phase::Up {
                    cloud::dispatch_cloud(
                        s,
                        CloudAction::End {
                            cloud: cloud.clone(),
                        },
                    );
                }
            }
            tx.instant();
        })
}

pub(super) fn strip(m: &CloudModel, t: Tokens, target: CloudTarget, key: &str, label: &str) -> El {
    let v = value(m, target);
    let revision = m.data_revision;
    let cloud = m.key.clone();
    let set = move |s: &mut Studio, next: f32| {
        if s.cloud_ui().drag.is_none() && next.is_finite() {
            cloud::dispatch_cloud(
                s,
                CloudAction::Nudge {
                    cloud: cloud.clone(),
                    target,
                    revision,
                    delta: next.clamp(0., 1.) - v,
                },
            );
        }
    };
    let step = set.clone();
    let limit = set.clone();
    let readout = format!("{:.2}%", v * 100.);
    let face = el()
        .size(96., 28.)
        .role("slider")
        .label(label.to_owned())
        .range_value(f64::from(v * 100.), 0., 100.)
        .range_step(1.)
        .a11y_value(readout.clone())
        .focus_ring(2., -1., t.accent)
        .on_step(move |s: &mut Studio, delta, _| step(s, v + delta as f32 * 0.01))
        .on_step_limit(move |s: &mut Studio, end, _| limit(s, if end { 1. } else { 0. }))
        .on_set_value(move |s: &mut Studio, next, _| set(s, next as f32 / 100.))
        .child(
            text(readout)
                .key(format!("grain-value-{key}"))
                .font(BODY)
                .color(t.accent)
                .absolute(4., 0.),
        )
        .child(el().size(96., 3.).fill(t.stroke).absolute(0., 22.))
        .child(el().size(96. * v, 3.).fill(t.accent).absolute(0., 22.))
        .child(
            el().size(6., 9.)
                .radius(2.)
                .fill(t.accent)
                .absolute(90. * v, 19.),
        );
    bind(face, format!("grain-{key}-slider"), m, 96., Some(target))
}

pub(super) fn view(
    s: &Studio,
    m: &CloudModel,
    t: Tokens,
    rate: u32,
    w: f32,
    h: f32,
    handles: bool,
) -> El {
    let prefix = format!("wui-cloud-{}", m.key);
    let mut shape = Shape::new();
    let mid = (h - 20.) * 0.5;
    let scale = mid - 8.;
    let start = m.crop_start * w;
    let end = m.crop_end * w;
    shape = shape.rect([start, 0., end - start, h - 20.], t.accent.alpha(0.05));
    for i in 1..16 {
        let x = i as f32 * w / 16.;
        let major = i % 4 == 0;
        shape = shape.rect(
            [
                x,
                if major { 0. } else { h - 24. },
                1.,
                if major { h - 20. } else { 4. },
            ],
            t.stroke.alpha(0.6),
        );
    }
    shape = shape.rect([0., mid, w, 1.], t.stroke);
    let bw = w / m.peaks.len() as f32;
    for (i, &(lo, hi)) in m.peaks.iter().enumerate() {
        let top = mid - hi.clamp(-1., 1.) * scale;
        let bottom = mid - lo.clamp(-1., 1.) * scale;
        shape = shape.rect(
            [i as f32 * bw, top, bw, (bottom - top).max(1.)],
            t.secondary,
        );
    }
    for (x, width) in [(0., start), (end, w - end)] {
        shape = shape.rect([x, 0., width, h - 20.], t.background.alpha(0.75));
    }
    let mut markers = el().size(w, h - 20.).absolute(0., 0.).a11y_hidden();
    if let Some(x) = cloud::position_x(m) {
        let half = cloud::spray_half_width(m, x) * w;
        let center = x * w;
        if half > 0. {
            markers = markers.child(
                el().key("grain-spray-range")
                    .size(half * 2., h - 20.)
                    .instant_changes()
                    .fill(t.accent.alpha(0.22))
                    .absolute(center - half, 0.),
            );
            shape = shape.rect([center - half, h - 24., half * 2., 4.], t.accent);
        }
        shape = shape.rect([(center - 1.).clamp(0., w - 2.), 0., 2., h - 20.], t.accent);
        markers = markers.child(
            el().key("grain-wave-position")
                .size(12., 8.)
                .radius(2.)
                .instant_changes()
                .fill(t.accent)
                .absolute((center - 6.).clamp(0., w - 12.), h - 28.),
        );
    }
    let active = editor::preview_edge(s).and_then(|(edge, valid)| valid.then_some(edge));
    for (edge, id, x, tab) in [
        (Edge::Start, "grain-wave-start", start, start),
        (Edge::End, "grain-wave-end", end, end - 8.),
    ] {
        let color = if active == Some(edge) {
            t.accent
        } else {
            t.text
        };
        shape = shape.rect([(x - 1.).clamp(0., w - 2.), 0., 2., h - 20.], color);
        markers = markers.child(
            el().key(id)
                .size(8., 16.)
                .radius(2.)
                .instant_changes()
                .fill(color)
                .absolute(tab.clamp(0., w - 8.), 0.),
        );
    }
    let face = el()
        .size(w, h)
        .fill(t.background)
        .focus_ring(2., -2., t.accent)
        .label("Verified clip waveform")
        .help("Drag edges to trim. [ moves Start one frame later; ] moves End one frame earlier. End is exclusive. Escape cancels a drag. Drag inside or use Left/Right for position, Page Up/Down for spray. Shift fine-tunes position and spray.")
        .child(canvas(shape.view_box(w, h)).size(w, h).absolute(0., 0.))
        .child(markers);
    let face = ruler(face, m, rate, t, w, h, active);
    let surface = bind(face, format!("{prefix}-surface"), m, w, None);
    let mut root = rune::col()
        .key(prefix)
        .role("group")
        .label("Granular cloud waveform")
        .gap(4.)
        .child(surface);
    if handles {
        root = root.child(crate::presentation::grain_handles::<Studio>(
            t,
            m,
            s.cloud_ui().drag.as_ref(),
        ));
    }
    root
}
