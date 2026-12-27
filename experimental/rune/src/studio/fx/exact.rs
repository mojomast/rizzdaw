//! Typed effect values use the same plain units, target and history path as
//! the knob. A delayed submit must never follow selection to another slot.
use super::*;
use rune::{Key, TextEdit, Tx};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Owner {
    target: DeviceTarget,
    device: DeviceId,
    desc: ParamDesc,
}

pub(super) struct Entry {
    owner: Owner,
    window: Option<String>,
    session: rizz_core::ProjectId,
    selection: Selection,
    pub(super) edit: TextEdit,
    error: Option<String>,
}

/// Keep wheel bursts local until Ended or the common idle deadline. This
/// avoids holding the document's undo group open across unrelated commands.
pub(super) struct Wheel {
    pub(super) owner: Owner,
    selection: Selection,
    session: rizz_core::ProjectId,
    window: Option<String>,
    original: f32,
    position: f64,
    due: f64,
}

impl Wheel {
    fn current(&self, s: &Studio) -> bool {
        self.session == s.session_id && self.selection.current(s) && self.owner.selected(s)
    }

    fn value(&self) -> f32 {
        let desc = self.owner.desc;
        if self.position as f32 == desc.normalize(self.original) {
            self.original
        } else {
            desc.denormalize(self.position as f32)
        }
    }
}

pub(super) fn preview(s: &Studio, device: DeviceId, desc: ParamDesc, value: f32) -> f32 {
    s.fx.wheel
        .as_ref()
        .filter(|w| w.owner.device == device && w.owner.desc == desc && w.current(s))
        .map_or(value, Wheel::value)
}

// Native blur leaves logical focus intact. Retire only the drafts owned
// by the deactivating window, even if its rack has already unmounted.
pub(crate) fn blur(s: &mut Studio, tx: &mut Tx) {
    let window = tx.window_key();
    let wheel = s.fx.wheel.take_if(|w| w.window.as_deref() == window);
    let entry = s.fx.entry.take_if(|e| e.window.as_deref() == window);
    if wheel.is_some() || entry.is_some() {
        tx.instant();
    }
}

pub(crate) fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(w) = &s.fx.wheel else { return false };
    if w.window.as_deref() != tx.window_key() {
        return false;
    }
    if !w.current(s) || tx.focused() != Some(format!("fx-param-{}", w.owner.desc.key).as_str()) {
        s.fx.wheel = None;
        return true;
    }
    if tx.clock() < w.due {
        tx.wake_at(w.due);
        return false;
    }
    w.owner.finish(s, tx)
}

impl Entry {
    fn current(&self, s: &Studio) -> bool {
        self.session == s.session_id && self.selection.current(s) && self.owner.selected(s)
    }
}

impl Owner {
    pub(super) fn set(self, s: &mut Studio, value: f32) {
        if self.selected(s) {
            s.run(|c| c.set_builtin_param(self.target, self.device, self.desc.key, value));
        }
    }

    pub(super) fn finish(self, s: &mut Studio, tx: &mut Tx) -> bool {
        let Some(w) = s.fx.wheel.take_if(|w| w.owner == self) else {
            return false;
        };
        let next = w.value();
        if w.current(s)
            && w.window.as_deref() == tx.window_key()
            && next != w.original
            && !s.song.ctl.undo_stack().in_gesture()
        {
            s.run(|ctl| ctl.set_builtin_param(self.target, self.device, self.desc.key, next));
        }
        tx.instant();
        true
    }

    pub(super) fn turn(self, s: &mut Studio, tx: &mut Tx, ticks: f32, fine: bool, value: f32) {
        if !self.selected(s) || s.song.ctl.undo_stack().in_gesture() {
            return;
        }
        let now = tx.clock();
        if s.fx.wheel.as_ref().is_some_and(|w| {
            !w.current(s) || w.owner != self || w.window.as_deref() != tx.window_key()
        }) {
            s.fx.wheel = None;
        }
        if s.fx.wheel.as_ref().is_some_and(|w| now >= w.due) {
            self.finish(s, tx);
        }
        if s.fx.wheel.is_none() {
            s.fx.wheel = Some(Wheel {
                owner: self,
                selection: Selection::capture(s),
                session: s.session_id,
                window: tx.window_key().map(str::to_owned),
                original: value,
                position: self.desc.normalize(value).into(),
                due: now,
            });
        }
        if let Some(w) = &mut s.fx.wheel {
            let scale = if fine { 1000. } else { 100. };
            w.position = (w.position + f64::from(ticks) / scale).clamp(0., 1.);
            w.due = now + rizzdaw_rune::controls::WHEEL_IDLE;
            tx.wake_at(w.due);
            tx.instant();
        }
    }

    pub(super) fn new(target: DeviceTarget, device: DeviceId, desc: ParamDesc) -> Self {
        Self {
            target,
            device,
            desc,
        }
    }

    fn selected(self, s: &Studio) -> bool {
        let doc = s.song.doc();
        let (target, slots) = match doc.tracks().get(s.track).filter(|_| !s.fx.master) {
            Some(t) if !rizz_engine::freeze::is_frozen(t) => {
                (DeviceTarget::Track(t.id()), t.devices())
            }
            Some(_) => return false,
            None => (DeviceTarget::Master, doc.master().devices()),
        };
        self.target == target
            && slots
                .iter()
                .find(|d| Some(d.id()) == s.fx.device)
                .or_else(|| slots.first())
                .is_some_and(|d| d.id() == self.device)
    }

    pub(super) fn begin(self, s: &mut Studio, tx: &mut Tx) {
        if !self.selected(s) || s.song.ctl.undo_stack().in_gesture() || self.desc.is_discrete() {
            return;
        }
        self.finish(s, tx);
        s.fx.entry = Some(Entry {
            owner: self,
            window: tx.window_key().map(str::to_owned),
            session: s.session_id,
            selection: Selection::capture(s),
            edit: TextEdit::default(),
            error: None,
        });
        tx.focus(format!("fx-entry-{}", self.desc.key), false);
        tx.instant();
    }

    fn close(self, s: &mut Studio, tx: &mut Tx) {
        if s.fx.entry.as_ref().is_some_and(|e| e.owner == self) {
            s.fx.entry = None;
            tx.focus(format!("fx-param-{}", self.desc.key), true);
            tx.instant();
        }
    }

    fn submit(self, s: &mut Studio, tx: &mut Tx) {
        let Some(entry) = s.fx.entry.as_ref().filter(|e| e.owner == self) else {
            return;
        };
        if entry.window.as_deref() != tx.window_key() {
            return;
        }
        if !entry.current(s) || s.song.ctl.undo_stack().in_gesture() {
            self.close(s, tx);
            return;
        }
        if entry.edit.text.trim().is_empty() {
            self.close(s, tx);
            return;
        }
        let Some(value) = parse(self.desc, &entry.edit.text) else {
            let message = format!(
                "{}: enter {} to {}",
                self.desc.name,
                display(self.desc, self.desc.min),
                display(self.desc, self.desc.max)
            );
            if let Some(entry) = s.fx.entry.as_mut() {
                entry.error = Some(message.clone());
                entry.edit.set_selection(0, entry.edit.text.len());
            }
            if !s.notice.starts_with("Save failed:") {
                s.notice = message;
            }
            let key = format!("fx-entry-{}", self.desc.key);
            tx.focus(&key, true);
            tx.instant();
            return;
        };
        self.close(s, tx);
        self.set(s, value);
    }

    pub(super) fn readout(
        self,
        s: &Studio,
        t: Tokens,
        number: El,
        width: f32,
        compact: bool,
    ) -> El {
        let key = self.desc.key;
        let name = self.desc.name;
        let Some(entry) =
            s.fx.entry
                .as_ref()
                .filter(|e| e.owner == self && e.current(s))
        else {
            return number
                .key(format!("fx-readout-{key}"))
                .role("button")
                .label(format!("Enter {name}"))
                .help(format!(
                    "Click to type {name}. Enter confirms · Esc cancels"
                ))
                .radius(3.)
                .hover_fill(t.background)
                .on_press(move |s: &mut Studio, tx: &mut Tx| self.begin(s, tx));
        };
        let color = if entry.error.is_some() {
            t.warning
        } else {
            t.accent
        };
        rune::text_input(&entry.edit, if compact { COMPACT_NUMBER } else { NUMBER })
            .key(format!("fx-entry-{key}"))
            .label(format!("Exact {name}"))
            .help(entry.error.clone().unwrap_or_else(|| {
                "Type a value with optional units. Enter confirms · Esc cancels".into()
            }))
            .single_line()
            .max_len(32)
            .size(width - 2., if compact { 16. } else { 20. })
            .padding(1.)
            .fill(t.background)
            .color(t.text)
            .radius(3.)
            .focus_ring(1., 1., color)
            .caret_color(t.accent)
            .on_mount(move |s: &mut Studio, tx| {
                tx.focus(format!("fx-entry-{key}"), false);
                if s.fx.overflow == Some(self.device) {
                    tx.scroll_into_view_in("fx-saturation-scroll", format!("fx-knob-{key}"));
                }
            })
            .on_edit_opt(move |s: &mut Studio| {
                s.fx.entry
                    .as_mut()
                    .filter(|e| e.owner == self)
                    .map(|e| &mut e.edit)
            })
            .on_submit(move |s: &mut Studio, tx| self.submit(s, tx))
            .on_input_key(move |s: &mut Studio, event, tx| {
                if event.key != Key::Escape {
                    return false;
                }
                self.close(s, tx);
                true
            })
            .on_focus_change(move |s: &mut Studio, focused, tx| {
                if !focused && s.fx.entry.as_ref().is_some_and(|e| e.owner == self) {
                    s.fx.entry = None;
                    tx.instant();
                }
            })
    }
}

pub(crate) fn escape(s: &mut Studio, tx: &mut Tx) -> bool {
    if s.fx
        .wheel
        .take_if(|w| w.window.as_deref() == tx.window_key())
        .is_some()
    {
        tx.instant();
        return true;
    }
    let Some(e) = &s.fx.entry else { return false };
    if e.window.as_deref() != tx.window_key() {
        return false;
    }
    e.owner.close(s, tx);
    true
}

/// Protect the first keystroke between opening the field and text focus.
pub(crate) fn capture(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let Some(entry) = s.fx.entry.as_ref() else {
        return false;
    };
    if entry.window.as_deref() != tx.window_key() {
        return false;
    }
    if !entry.current(s) {
        s.fx.entry = None;
        return false;
    }
    let owner = entry.owner;
    match event.key {
        Key::Modifier { .. } | Key::Media(_) => return false,
        Key::Escape => owner.close(s, tx),
        Key::Enter => owner.submit(s, tx),
        _ => {
            if let Some(e) = &mut s.fx.entry {
                e.edit.key_in_on(event, None, tx.key_platform());
            }
            tx.focus(format!("fx-entry-{}", owner.desc.key), false);
            tx.instant();
        }
    }
    true
}

fn parse(desc: ParamDesc, input: &str) -> Option<f32> {
    if desc.is_discrete() {
        return None;
    }
    let lower = input.trim().to_ascii_lowercase();
    let s = lower.as_str();
    let suffix = |unit: &str| s.strip_suffix(unit).unwrap_or(s).trim_end();
    let (number, factor) = match desc.unit {
        ParamUnit::Hz if s.ends_with("khz") => (suffix("khz"), 1000.),
        ParamUnit::Hz => (suffix("hz"), 1.),
        ParamUnit::Ms if s.ends_with("ms") => (suffix("ms"), 1.),
        ParamUnit::Ms if s.ends_with('s') => (suffix("s"), 1000.),
        ParamUnit::Db => (suffix("db"), 1.),
        ParamUnit::Ratio => (suffix(":1"), 1.),
        ParamUnit::Percent => (suffix("%"), 1.),
        ParamUnit::Pan if matches!(s, "center" | "centre" | "c") => ("0", 1.),
        ParamUnit::Pan if s.ends_with(['l', 'r']) => {
            let amount = s[..s.len() - 1].trim_end();
            if amount.starts_with(['+', '-']) {
                return None;
            }
            (
                amount.strip_suffix('%').unwrap_or(amount).trim_end(),
                if s.ends_with('l') { -0.01 } else { 0.01 },
            )
        }
        ParamUnit::Pan if s.ends_with('%') => (suffix("%"), 0.01),
        _ => (s, 1.),
    };
    let value = number.parse::<f64>().ok()? * factor;
    let result = value as f32;
    // Compare the shortest round-trip decimal endpoints as well as their
    // binary values. Widening 0.1f32 alone excludes a typed Q of exactly 0.1.
    let endpoint = |bound: f32| bound.to_string().parse::<f64>().ok();
    let within = (f64::from(desc.min)..=f64::from(desc.max)).contains(&value)
        || (result == desc.min && value == endpoint(desc.min)?)
        || (result == desc.max && value == endpoint(desc.max)?);
    (value.is_finite() && result.is_finite() && within).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_units_use_plain_descriptor_values() {
        use BuiltinKind::*;
        for (kind, key, input, expected) in [
            (Filter, "freq_hz", "1.5 kHz", 1500.),
            (Filter, "freq_hz", "750 Hz", 750.),
            (GainPan, "gain_db", "-3.5 dB", -3.5),
            (Compressor, "release_ms", "125 ms", 125.),
            (Compressor, "release_ms", "0.5 s", 500.),
            (Compressor, "ratio", "4:1", 4.),
            (Compressor, "mix", "25%", 25.),
            (GainPan, "pan", "25% l", -0.25),
            (GainPan, "pan", "0.375", 0.375),
            (GainPan, "pan", "Center", 0.),
        ] {
            let desc = find_desc(rizz_dsp::builtin_params(kind), key);
            assert_eq!(desc.key, key);
            assert_eq!(parse(desc, input), Some(expected), "{input}");
            assert_eq!(
                parse(desc, &display(desc, expected)),
                Some(expected),
                "{input}"
            );
        }
        let q = rizz_dsp::equalizer::ROWS[2][4];
        assert_eq!(parse(q, "0.1"), Some(0.1));
        assert_eq!(parse(q, "0.0999999999"), None);
        let desc = find_desc(rizz_dsp::builtin_params(GainPan), "pan");
        for invalid in [
            "1.000000001",
            "NaN",
            "inf",
            "2 dB",
            "20 Hz",
            "-20% R",
            "LR",
            "",
        ] {
            assert_eq!(parse(desc, invalid), None, "{invalid}");
        }
    }
}
