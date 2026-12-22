//! Physical controls belong to the verified crop, never the F19 snapshot.
//! Drag and text previews stay local until release or a valid submission.
use super::{Origin, Studio, Tokens, editor, instrument, interrupt};
use crate::design::{CAPTION, NUMBER};
use rune::{El, Key, Phase, TextEdit, col, el, row, text, text_input};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Texture {
    pub size_ms: f32,
    pub density: f32,
    pub pitch: f32,
}

impl Default for Texture {
    fn default() -> Self {
        Self {
            size_ms: 80.,
            density: 20.,
            pitch: 0.,
        }
    }
}

impl Texture {
    pub(super) fn valid(self) -> bool {
        [Field::Size, Field::Density, Field::Pitch]
            .into_iter()
            .all(|field| {
                let value = field.value(self);
                value.is_finite() && field.bounded(value) == value
            })
    }

    pub(super) fn onset_ms(self) -> f32 {
        1000. / self.density
    }

    fn update(&mut self, field: Field, value: f32) {
        match field {
            Field::Size => self.size_ms = value,
            Field::Density => self.density = value,
            Field::Pitch => self.pitch = value,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Field {
    Size,
    Density,
    Pitch,
}

impl Field {
    fn spec(self) -> (&'static str, &'static str, &'static str, f32, f32) {
        match self {
            Self::Size => ("grain-size", "Size", "ms", 1., 500.),
            // Leave time for at least one spawn inside the 450 ms key gate.
            Self::Density => ("grain-density", "Density", "grains/s", 4., 100.),
            Self::Pitch => ("grain-pitch", "Pitch trim", "st", -24., 24.),
        }
    }

    fn value(self, texture: Texture) -> f32 {
        match self {
            Self::Size => texture.size_ms,
            Self::Density => texture.density,
            Self::Pitch => texture.pitch,
        }
    }

    fn parse(self, input: &str) -> Option<f32> {
        let (_, _, unit, min, max) = self.spec();
        let input = input.trim();
        let v: f32 = input
            .strip_suffix(unit)
            .unwrap_or(input)
            .trim_end()
            .parse()
            .ok()?;
        // Readout and authored value always agree, including fractional steps.
        ((min..=max).contains(&v) && v == (v * 10.).round() / 10.).then_some(v)
    }

    fn bounded(self, value: f32) -> f32 {
        let (_, _, _, min, max) = self.spec();
        (value.clamp(min, max) * 10.).round() / 10.
    }
}

pub(super) enum Edit {
    Drag(Field, f32),
    Entry(Field, TextEdit),
}

pub(super) fn entry_hint(s: &Studio) -> Option<String> {
    let Edit::Entry(field, edit) = s.grain_panel.texture_edit.as_ref()? else {
        return None;
    };
    let (_, _, unit, min, max) = field.spec();
    Some(if field.parse(&edit.text).is_some() {
        "Enter sets · Esc cancels".into()
    } else {
        format!("{min}–{max} {unit} · tenths")
    })
}

fn current(s: &Studio, revision: u64) -> bool {
    editor::current(s, revision)
        && s.grain_panel.presets.is_none()
        && s.grain_panel
            .capture
            .as_ref()
            .is_some_and(|c| matches!(c.origin, Origin::Clip { .. }))
        && s.grain_panel.entry.is_none()
        && s.grain_panel.ui.drag.is_none()
}

fn begin(s: &mut Studio, revision: u64, edit: Edit) {
    if current(s, revision) && s.grain_panel.texture_edit.is_none() {
        instrument::interrupt(s);
        s.grain_panel.texture_edit = Some(edit);
    }
}

pub(super) fn set(s: &mut Studio, revision: u64, field: Field, value: f32) {
    if !current(s, revision) || s.grain_panel.texture_edit.is_some() || !value.is_finite() {
        return;
    }
    let Some(Origin::Clip { texture, .. }) = s.grain_panel.capture.as_mut().map(|c| &mut c.origin)
    else {
        return;
    };
    let value = field.bounded(value);
    if field.value(*texture) == value {
        return;
    }
    texture.update(field, value);
    // Bump the capture generation and retire the dry monitor. A running
    // worker still owns its slot but cannot arm keys or import an old take.
    interrupt(s);
}

fn input(t: Tokens, field: Field, edit: &TextEdit, revision: u64) -> El {
    let (key, label, unit, min, max) = field.spec();
    let valid = field.parse(&edit.text).is_some();
    text_input(edit, NUMBER)
        .key(format!("{key}-entry"))
        .label(format!("{label}, {min} to {max} {unit}, one decimal place"))
        .single_line()
        .max_len(24)
        .size(108., 32.)
        .padding(4.)
        .fill(t.background)
        .color(t.text)
        .border(1., if valid { t.accent } else { t.danger })
        .on_mount(move |_: &mut Studio, tx| tx.focus(format!("{key}-entry"), false))
        .on_edit_opt(move |s: &mut Studio| {
            if current(s, revision)
                && let Some(Edit::Entry(f, e)) = &mut s.grain_panel.texture_edit
                && *f == field
            {
                return Some(e);
            }
            None
        })
        .on_submit(move |s: &mut Studio, tx| {
            if current(s, revision)
                && let Some(Edit::Entry(f, e)) = &s.grain_panel.texture_edit
                && *f == field
                && let Some(value) = field.parse(&e.text)
            {
                s.grain_panel.texture_edit = None;
                set(s, revision, field, value);
                tx.focus(key, true);
            }
            tx.instant();
        })
        .on_input_key(move |s: &mut Studio, ev, tx| {
            if ev.key != Key::Escape
                || !current(s, revision)
                || !matches!(&s.grain_panel.texture_edit, Some(Edit::Entry(f, _)) if *f == field)
            {
                return false;
            }
            s.grain_panel.texture_edit = None;
            tx.focus(key, true);
            tx.instant();
            true
        })
        .on_focus_change(move |s: &mut Studio, focused, tx| {
            if !focused
                && current(s, revision)
                && matches!(&s.grain_panel.texture_edit, Some(Edit::Entry(f, _)) if *f == field)
            {
                s.grain_panel.texture_edit = None;
                tx.instant();
            }
        })
}

fn control(s: &Studio, t: Tokens, width: f32, field: Field, value: f32, revision: u64) -> El {
    let (key, label, unit, min, max) = field.spec();
    let readout = format!("{value} {unit}");
    let effect = match field {
        Field::Size => "Duration of each grain. Longer grains overlap more.",
        Field::Density => "Grains per second. Higher density starts the first grain sooner.",
        Field::Pitch => {
            "Semitones relative to C4. MIDI note − 60 + trim is limited to ±24 semitones."
        }
    };
    let help = format!(
        "{effect} {label}: {min} to {max} {unit}. Drag or use arrows, Shift for tenths. Enter or click the number to type. Delete resets."
    );
    let open = move |s: &mut Studio| {
        let seed = value.to_string();
        let mut edit = TextEdit::new(&seed);
        edit.set_selection(0, seed.len());
        begin(s, revision, Edit::Entry(field, edit));
    };
    let number = if let Some(Edit::Entry(f, edit)) = &s.grain_panel.texture_edit
        && *f == field
    {
        input(t, field, edit, revision)
    } else {
        el().key(format!("{key}-value"))
            .role("button")
            .focusable(true)
            .focus_ring(2., -1., t.accent)
            .press_on_return()
            .size(108., 32.)
            .center()
            .radius(t.control_radius)
            .fill(t.raised)
            .hover_fill(t.stroke)
            .label(format!("Enter {label} in {unit}"))
            .help(help.clone())
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                open(s);
                tx.instant();
            })
            .child(
                text(readout.clone())
                    .key(format!("{key}-readout"))
                    .font(NUMBER)
                    .color(t.accent),
            )
    };
    let travel = width - 112.;
    let x = (value - min) / (max - min) * (travel - 6.);
    let base = if field == Field::Pitch {
        (travel - 6.) / 2.
    } else {
        0.
    };
    let slider = el()
        .key(key)
        .size(travel, 32.)
        .role("slider")
        .label(label)
        .help(help)
        .range_value(value.into(), min.into(), max.into())
        .range_step(1.)
        .a11y_value(readout)
        .focusable(true)
        .focus_ring(2., -1., t.accent)
        .instant_changes()
        .child(text(label).font(CAPTION).color(t.text).absolute(2., 0.))
        .child(
            el().size(travel, 4.)
                .radius(2.)
                .fill(t.stroke)
                .absolute(0., 22.),
        )
        .child(
            el().size((x - base).abs(), 4.)
                .fill(t.accent)
                .absolute(x.min(base) + 3., 22.),
        )
        .child(
            el().size(6., 12.)
                .radius(3.)
                .fill(t.accent)
                .absolute(x, 18.),
        )
        .on_step(move |s: &mut Studio, delta, tx| {
            set(s, revision, field, value + delta as f32);
            tx.instant();
        })
        .on_step_limit(move |s: &mut Studio, end, tx| {
            set(s, revision, field, if end { max } else { min });
            tx.instant();
        })
        .on_set_value(move |s: &mut Studio, v, tx| {
            set(s, revision, field, v as f32);
            tx.instant();
        });
    let slider = slider
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo || !current(s, revision) {
                return false;
            }
            let step = if ev.mods.shift { 0.1 } else { 1. };
            let dragging =
                matches!(s.grain_panel.texture_edit, Some(Edit::Drag(f, _)) if f == field);
            match ev.key {
                Key::Enter => open(s),
                Key::Right | Key::Up => set(s, revision, field, value + step),
                Key::Left | Key::Down => set(s, revision, field, value - step),
                Key::Home => set(s, revision, field, min),
                Key::End => set(s, revision, field, max),
                Key::Delete => set(s, revision, field, field.value(Texture::default())),
                Key::Escape if dragging => s.grain_panel.texture_edit = None,
                _ => return false,
            }
            tx.instant();
            true
        })
        .on_drag(move |s: &mut Studio, d, tx| {
            if !current(s, revision) {
                return;
            }
            let fraction = ((d.x - 3.) / (travel - 6.)).clamp(0., 1.);
            let next = (min + fraction * (max - min)).round();
            if d.phase == Phase::Down {
                tx.focus(key, false);
                begin(s, revision, Edit::Drag(field, value));
            }
            if let Some(Edit::Drag(f, v)) = &mut s.grain_panel.texture_edit
                && *f == field
            {
                if d.phase == Phase::Up {
                    s.grain_panel.texture_edit = None;
                    if !d.cancelled() {
                        set(s, revision, field, next);
                    }
                } else if next.is_finite() {
                    *v = next;
                }
            }
            tx.instant();
        });
    row().size(width, 32.).gap(4.).child(slider).child(number)
}

pub(super) fn shown(s: &Studio, mut texture: Texture) -> Texture {
    if let Some(Edit::Drag(field, value)) = s.grain_panel.texture_edit {
        texture.update(field, value);
    }
    texture
}

pub(super) fn height(width: f32) -> f32 {
    if width >= 600. { 32. } else { 110. }
}

pub(super) fn view(s: &Studio, t: Tokens, width: f32, revision: u64, texture: Texture) -> El {
    let (mut controls, w) = if width >= 600. {
        (row().gap(12.), (width - 24.) / 3.)
    } else {
        (col().gap(7.), width)
    };
    for f in [Field::Size, Field::Density, Field::Pitch] {
        controls = controls.child(control(s, t, w, f, f.value(texture), revision));
    }
    controls.key("grain-texture")
}
