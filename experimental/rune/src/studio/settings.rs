use super::{Palette, Studio};
use rizz_audio_io::{AudioBackend, AudioSettings, CpalBackend, DeviceInfo};
use rizzdaw_rune::design::tooltip;
use rune::{Color, El, Key, ScrollSpec, el, text};

#[derive(Default)]
pub struct State {
    #[cfg(test)]
    pub(super) test_output: Option<fn(Option<AudioSettings>) -> anyhow::Result<bool>>,
    devices: Vec<DeviceInfo>,
    /// Index of the synthetic not-present entry in `devices`, when the
    /// selected device is missing from the enumeration. Kept separate from
    /// the list so the choice stays visible instead of collapsing onto the
    /// system default.
    absent: Option<usize>,
    /// The pending selection is a device identity, not a list position: a
    /// re-enumeration can reorder, rename or drop entries, and an index would
    /// silently retarget the musician's choice. `None` is the system default.
    sel_id: Option<String>,
    sel_name: Option<String>,
    rate: usize,
    buffer: usize,
    pub reduced: bool,
    pub hide_overview: bool,
    /// Open output-device picker. The picker only edits the request; hardware
    //  application stays behind the Apply button exactly as before.
    picker: bool,
    /// Roving keyboard row inside the picker.
    hot: usize,
}

impl State {
    /// Seed the pending selection from the remembered output. Construction
    /// and session rebuilds both call this; Refresh deliberately does not —
    /// reseeding there would stomp a pending edit the musician is still making.
    pub fn seed_request(&mut self, layout: &super::layout::Layout) {
        self.sel_id = layout.audio_device_id.clone();
        self.sel_name = layout.audio_device_name.clone();
        self.rate = layout
            .audio_sample_rate
            .and_then(|r| RATES.iter().position(|&x| x == r))
            .unwrap_or(0);
        self.buffer = layout
            .audio_buffer_size
            .and_then(|b| BUFFERS.iter().position(|&x| x == b))
            .unwrap_or(0);
    }

    /// Re-anchor the selection after a re-enumeration: the stable id first,
    /// then a still-valid name (adopting the device's fresh id). A device
    /// missing from the enumeration stays visible as a marked synthetic
    /// entry — the musician must see that their choice is absent, not watch
    /// it silently revert to the system default. A legacy memory carrying
    /// only a name (no id) is still a real choice: it re-anchors by name or
    /// stays visible as absent, keyed on the name itself — harmless because
    /// the backend's own resolution falls back to the name anyway.
    fn resolve(&mut self) {
        self.absent = None;
        if self.sel_id.is_none()
            && let Some(name) = self.sel_name.clone()
        {
            if let Some(d) = self.devices.iter().find(|d| d.name == name) {
                self.sel_id = Some(d.id.clone());
            } else {
                self.sel_id = Some(name);
            }
        }
        let Some(id) = self.sel_id.clone() else {
            return;
        };
        if self.devices.iter().any(|d| d.id == id) {
            return;
        }
        if let Some(name) = self.sel_name.clone()
            && let Some(d) = self.devices.iter().find(|d| d.name == name)
        {
            self.sel_id = Some(d.id.clone());
            return;
        }
        let name = self
            .sel_name
            .clone()
            .unwrap_or_else(|| "Remembered output".into());
        self.devices.insert(
            0,
            DeviceInfo {
                id,
                name,
                is_default: false,
                sample_rates: Vec::new(),
                default_rate: 0,
                buffer_range: None,
                channels: 0,
            },
        );
        self.absent = Some(0);
    }

    fn selected_row(&self) -> usize {
        self.sel_id
            .as_ref()
            .and_then(|id| self.devices.iter().position(|d| d.id == *id))
            .map_or(0, |index| index + 1)
    }

    fn select_row(&mut self, row: usize) {
        if row == 0 {
            self.sel_id = None;
            self.sel_name = None;
        } else if let Some(device) = self.devices.get(row - 1) {
            self.sel_id = Some(device.id.clone());
            self.sel_name = Some(device.name.clone());
        }
    }

    /// Advance the pending selection through System default plus every
    /// enumerated device. Without an enumeration the only meaningful move is
    /// back to the default — there is nothing else to offer yet.
    #[cfg(test)]
    fn cycle(&mut self) {
        self.select_row((self.selected_row() + 1) % (self.devices.len() + 1));
    }
}

const RATES: &[u32] = &[0, 44100, 48000, 88200, 96000, 176400, 192000];
const BUFFERS: &[u32] = &[0, 64, 128, 256, 512, 1024, 2048];

fn list(s: &mut Studio) {
    match CpalBackend::new().and_then(|backend| backend.output_devices()) {
        Ok(devices) => {
            s.notice = format!("Found {} audio outputs", devices.len());
            s.settings.devices = devices;
            s.settings.resolve();
        }
        Err(e) => s.notice = e.to_string(),
    }
}

fn open_output(s: &mut Studio, request: Option<AudioSettings>) -> anyhow::Result<bool> {
    #[cfg(test)]
    if let Some(configure) = s.settings.test_output {
        return configure(request);
    }
    s.song.ctl.configure_output(request)?;
    Ok(s.song.ctl.telemetry().null_audio)
}

fn configure_output(s: &mut Studio, request: Option<AudioSettings>) -> anyhow::Result<()> {
    s.null = open_output(s, request)?;
    // Successful replacement retires independent streams and pending starts,
    // even when both the old and the new driver are audible.
    crate::forge::output_changed(s);
    crate::browser::stop_preview(s);
    crate::takes::revoke_preview(s);
    Ok(())
}

fn apply(s: &mut Studio, silent: bool) {
    if s.playing || s.record.active() || s.output.busy() {
        s.notice = "Stop playback and finish any recording or export first".into();
        return;
    }
    let state = &s.settings;
    let request = (!silent).then(|| AudioSettings {
        device_id: state.sel_id.clone(),
        device_name: state.sel_name.clone(),
        sample_rate: (state.rate != 0).then_some(RATES[state.rate]),
        buffer_size: (state.buffer != 0).then_some(BUFFERS[state.buffer]),
    });
    let applied = request.clone();
    if let Err(e) = configure_output(s, request) {
        // A failed apply is non-destructive: the remembered output survives
        // so a later retry or the next launch can still restore it.
        s.notice = format!("Output unchanged: {e:#}");
        return;
    }
    // A successful hardware apply is deliberate musician intent — remember
    // the device (id first, name as the re-enumeration fallback) plus the
    // rate and buffer of the same gesture, so the next launch reopens the
    // same output. An explicit plain-system-default apply is just as
    // deliberate: it clears the memory. A default-device apply with a custom
    // rate or buffer is a real combination and persists with no device id.
    // The silent driver is a session-only diagnostic and is never persisted:
    // boot always tries real output first.
    if !silent && let Some(req) = &applied {
        let plain_default = req.device_id.is_none()
            && req.device_name.is_none()
            && req.sample_rate.is_none()
            && req.buffer_size.is_none();
        if plain_default {
            s.layout.audio_device_id = None;
            s.layout.audio_device_name = None;
            s.layout.audio_sample_rate = None;
            s.layout.audio_buffer_size = None;
        } else {
            s.layout.audio_device_id = req.device_id.clone();
            s.layout.audio_device_name = req.device_name.clone();
            s.layout.audio_sample_rate = req.sample_rate;
            s.layout.audio_buffer_size = req.buffer_size;
        }
        s.layout.mark();
    }
    s.null_explicit = silent;
    s.lost = false;
    s.frame = None;
    s.seek(s.position);
    if s.notice.is_empty() {
        s.notice = format!(
            "Output: {}  /  {} Hz",
            s.song.ctl.output_name(),
            s.song.ctl.render_rate()
        );
    }
}

/// Retry output reattempts the remembered intent — never the pending
/// settings edit, and never destructively: a failed retry leaves the memory
/// exactly as it was, so the next retry or launch can still succeed. With no
/// memory the retry reopens the system default — real hardware, never the
/// silent driver: `configure_output` treats `None` as the diagnostic
/// `FakeBackend`, which always "succeeds" without probing anything, so the
/// request is always `Some` here. A successful retry is also the way back
/// from the explicit silent driver, so it clears the session-only silence
/// flag.
fn retry(s: &mut Studio) {
    if s.playing || s.record.active() || s.output.busy() {
        s.notice = "Stop playback and finish any recording or export first".into();
        return;
    }
    let remembered = s.layout.audio_device_id.is_some()
        || s.layout.audio_device_name.is_some()
        || s.layout.audio_sample_rate.is_some()
        || s.layout.audio_buffer_size.is_some();
    let request = if remembered {
        AudioSettings {
            device_id: s.layout.audio_device_id.clone(),
            device_name: s.layout.audio_device_name.clone(),
            sample_rate: s.layout.audio_sample_rate,
            buffer_size: s.layout.audio_buffer_size,
        }
    } else {
        AudioSettings::default()
    };
    match configure_output(s, Some(request)) {
        Ok(()) => {
            s.null_explicit = false;
            s.lost = false;
            s.frame = None;
            s.seek(s.position);
            s.notice = format!(
                "Output: {}  /  {} Hz",
                s.song.ctl.output_name(),
                s.song.ctl.render_rate()
            );
        }
        Err(e) => {
            s.null = s.song.ctl.telemetry().null_audio;
            if s.null {
                crate::revoke_previews(s);
            }
            s.notice = if remembered {
                format!(
                    "Output still unavailable: {e:#} — the remembered device is kept; plug it in or choose another output"
                )
            } else {
                format!(
                    "Output still unavailable: {e:#} — plug in a device or choose another output"
                )
            };
        }
    }
}

pub fn motion(s: &mut Studio) {
    s.settings.reduced = !s.settings.reduced;
    s.notice = if s.settings.reduced {
        "Reduced motion"
    } else {
        "Follow system motion preference"
    }
    .into();
}

fn zoom_set(s: &mut Studio, k: f32) {
    let k = (k * 100.).round().clamp(50., 200.) / 100.;
    s.ui_zoom = k;
    s.layout.ui_zoom = Some(k);
    s.layout.mark();
    s.notice = format!("Interface density {}%", (k * 100.).round() as i32);
}

pub fn zoom_out(s: &mut Studio) {
    zoom_set(s, s.ui_zoom - 0.05);
}

pub fn zoom_in(s: &mut Studio) {
    zoom_set(s, s.ui_zoom + 0.05);
}

pub fn zoom_reset(s: &mut Studio) {
    zoom_set(s, 1.0);
}

pub fn overview(s: &mut Studio) {
    s.settings.hide_overview = !s.settings.hide_overview;
    s.notice = if s.settings.hide_overview {
        "Song overview hidden"
    } else {
        "Song overview enabled when zoomed in"
    }
    .into();
}

const PICK_ROW: f32 = 24.0;
const PICK_PAD: f32 = 5.0;
const PICK_W: f32 = 390.0;
const PICK_MAX_H: f32 = 308.0;

fn rows(s: &Studio) -> usize {
    1 + s.settings.devices.len()
}

fn pick(s: &mut Studio, tx: &mut rune::Tx, index: usize) {
    s.settings.select_row(index);
    s.settings.picker = false;
    tx.focus("output-device", true);
    tx.instant();
}

fn cancel_picker(s: &mut Studio, tx: &mut rune::Tx) {
    if s.settings.picker {
        s.settings.picker = false;
        tx.focus("output-device", true);
        tx.instant();
    }
}

fn open_picker(s: &mut Studio, tx: &mut rune::Tx) {
    s.settings.picker = true;
    s.settings.hot = s.settings.selected_row();
    let hot = s.settings.hot;
    tx.focus(format!("output-pick-{hot}"), true);
    tx.instant();
}

fn rove_picker(s: &mut Studio, tx: &mut rune::Tx, delta: isize) {
    let len = rows(s) as isize;
    if len == 0 {
        return;
    }
    let next = (s.settings.hot as isize + delta).rem_euclid(len) as usize;
    s.settings.hot = next;
    tx.focus(format!("output-pick-{next}"), true);
    tx.instant();
}

/// The named endpoint picker: every output the refresh found, by name, plus
/// the system default — replacing the old click-to-cycle button, which hid
/// the list and forced one blind step per click. The overlay is a light-
/// dismiss popup in the board menu's shape: click or Enter picks, Escape
/// and outside presses cancel, and either way the choice only edits the
/// requested device — hardware application still waits for Apply.
fn picker_overlay(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    if !s.settings.picker {
        return el();
    }
    let u = p.scale;
    let row_count = rows(s);
    let width = PICK_W * u;
    let content_h = row_count as f32 * PICK_ROW * u + 2.0 * PICK_PAD * u;
    let height = content_h.min(PICK_MAX_H * u);
    let x = 140.0 * u;
    let y = (146.0 * u + 34.0 * u).min((h - height - 8.0).max(8.0));
    let selected = s.settings.selected_row();
    let hot = s.settings.hot;

    let scrim = el()
        .key("output-picker-scrim")
        .role("none")
        .absolute(0.0, 0.0)
        .size(w, h)
        .hover_passes_below()
        .press_on_down()
        .on_press(|s: &mut Studio, tx: &mut rune::Tx| cancel_picker(s, tx))
        .on_wheel(|s: &mut Studio, _, tx: &mut rune::Tx| {
            cancel_picker(s, tx);
            true
        });

    let mut list = el().size(width - 2.0 * PICK_PAD * u, content_h);
    for i in 0..row_count {
        let name = if i == 0 {
            "System default".to_owned()
        } else {
            s.settings
                .devices
                .get(i - 1)
                .map(|d| d.name.clone())
                .unwrap_or_default()
        };
        let current = i == selected;
        let is_hot = i == hot;
        list = list.child(
            el().key(format!("output-pick-{i}"))
                .role("menuitem")
                .label(if current {
                    format!("{name}, current output request")
                } else {
                    name.clone()
                })
                .size(width - 2.0 * PICK_PAD * u, PICK_ROW * u)
                .absolute(0.0, i as f32 * PICK_ROW * u)
                .radius(5.0 * u)
                .fill(if is_hot {
                    p.grid.mix(p.ink, 0.18)
                } else if current {
                    p.grid.mix(p.accent, 0.25)
                } else {
                    Color::BLACK.alpha(0.0)
                })
                .hover_fill(p.grid.mix(p.ink, 0.18))
                .focusable(true)
                .focus_ring(2.0, 1.0, p.accent)
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| pick(s, tx, i))
                .child(
                    text(name)
                        .font(rizzdaw_rune::design::CAPTION)
                        .color(if current { p.accent } else { p.ink })
                        .max_lines(1)
                        .absolute(10.0 * u, 6.0 * u),
                ),
        );
    }

    let popup = el()
        .key("output-picker-popup")
        .role("menu")
        .label("Output device picker")
        .absolute(x, y)
        .size(width, height)
        .fill(p.panel)
        .radius(8.0 * u)
        .border(1.0, p.grid)
        .clip_rounded(8.0 * u)
        .shadow(7.0, 20.0, Color::BLACK.alpha(0.48))
        .on_press(|_: &mut Studio, _: &mut rune::Tx| {})
        .on_escape(|s: &mut Studio, tx: &mut rune::Tx| cancel_picker(s, tx))
        .key_layer(|s: &mut Studio, ev, tx: &mut rune::Tx| {
            if ev.mods.cmd || ev.mods.alt {
                return false;
            }
            match ev.key {
                Key::Down => {
                    rove_picker(s, tx, 1);
                    true
                }
                Key::Up => {
                    rove_picker(s, tx, -1);
                    true
                }
                Key::Enter => {
                    if s.settings.picker {
                        let hot = s.settings.hot;
                        pick(s, tx, hot);
                    }
                    true
                }
                _ => false,
            }
        })
        .child(
            el().absolute(PICK_PAD * u, PICK_PAD * u)
                .size(width - 2.0 * PICK_PAD * u, height - 2.0 * PICK_PAD * u)
                .scroll(ScrollSpec::default())
                .child(list),
        );

    el().key("output-picker-overlay")
        .size(w, h)
        .absolute(0.0, 0.0)
        .child(scrim)
        .child(popup)
}

fn output_choices(s: &Studio, p: &Palette, rate: bool) -> El {
    let u = p.scale;
    let state = &s.settings;
    let hz = match RATES[state.rate] {
        0 => s.song.ctl.render_rate().max(1),
        requested => requested,
    };
    let (key, title, values, selected) = if rate {
        ("output-rate", "Rate · kHz".to_owned(), RATES, state.rate)
    } else {
        let title = match BUFFERS[state.buffer] {
            0 => "Buffer".to_owned(),
            n => format!("Buf {:.1} ms", 1000. * n as f64 / hz as f64),
        };
        ("output-buffer", title, BUFFERS, state.buffer)
    };
    let mut row = el()
        .key(key)
        .size(500. * u, 28. * u)
        .child(p.label(title, 13., 600., p.dim).absolute(0., 5. * u));
    for (i, &value) in values.iter().enumerate() {
        let (caption, detail) = if value == 0 {
            (
                "Auto".to_owned(),
                if rate {
                    "Default sample rate"
                } else {
                    "Default buffer size"
                }
                .to_owned(),
            )
        } else if rate {
            (
                (value as f64 / 1000.).to_string(),
                format!("Sample rate {value} Hz"),
            )
        } else {
            (
                value.to_string(),
                format!(
                    "Buffer {value} samples · {:.1} ms per buffer at {hz} Hz",
                    1000. * value as f64 / hz as f64
                ),
            )
        };
        let active = selected == i;
        row = row.child(
            p.control(&format!("{key}-{value}"), &caption, 56., active, move |s| {
                if rate {
                    s.settings.rate = i;
                } else {
                    s.settings.buffer = i;
                }
            })
            .label(if active {
                format!("{detail}, selected")
            } else {
                detail.clone()
            })
            .help(format!(
                "{detail}. Choose Apply output to use this setting."
            ))
            .press_on_return()
            .absolute((84. + i as f32 * 60.) * u, 0.),
        );
    }
    row
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let state = &s.settings;
    let name = match &state.sel_id {
        None => state
            .sel_name
            .clone()
            .unwrap_or_else(|| "System default".to_owned()),
        Some(id) => {
            let base = state
                .devices
                .iter()
                .find(|d| &d.id == id)
                .map(|d| d.name.clone())
                .or_else(|| state.sel_name.clone())
                .unwrap_or_else(|| "Remembered output".into());
            let missing = state
                .absent
                .and_then(|ix| state.devices.get(ix))
                .is_some_and(|d| &d.id == id);
            if missing {
                format!("{base} · not connected")
            } else {
                base
            }
        }
    };
    let name: String = name.chars().take(45).collect();
    let live = if s.lost {
        "Output disconnected · reconnect the device and choose Retry output".into()
    } else if s.null {
        "Output off · choose a device below to hear playback".into()
    } else {
        format!(
            "{}    /    {} Hz",
            s.song
                .ctl
                .output_name()
                .chars()
                .take(42)
                .collect::<String>(),
            s.song.ctl.render_rate()
        )
    };
    let mut panel = el()
        .key("studio-settings")
        .size(w, h)
        .fill(p.panel)
        .child(
            p.label("Output & display", 22., 700., p.accent)
                .absolute(30. * u, 24. * u),
        )
        .child(p.label(live, 15., 600., if s.null || s.lost { p.accent } else { p.dim })
            .key("output-current")
            .absolute(30. * u, 66. * u))
        .child(
            p.label("PLAYBACK DEVICE", 12., 700., p.accent)
                .absolute(30. * u, 118. * u),
        )
        .child(
            p.control("output-list", "Refresh", 100., false, list)
                .absolute(30. * u, 146. * u),
        )
        .child(
            p.control_tx("output-device", &name, 390., false, |s, tx| {
                if s.settings.picker {
                    cancel_picker(s, tx);
                } else {
                    open_picker(s, tx);
                }
            })
            .absolute(140. * u, 146. * u),
        )
        .child(output_choices(s, p, true).absolute(30. * u, 180. * u))
        .child(output_choices(s, p, false).absolute(30. * u, 212. * u))
        .child(
            p.control("output-apply", "Apply output", 215., true, |s| {
                apply(s, false)
            })
            .absolute(30. * u, 246. * u),
        )
        .child(
            p.control("output-silent", "Turn output off", 170., false, |s| {
                apply(s, true)
            })
            .help("Work without sound for this session. Your saved device choice stays the same.")
            .absolute(255. * u, 246. * u),
        )
        .child(
            tooltip(
                p.control("output-retry", "Retry output", 140., false, retry),
                "Reconnect to your saved device or the system default. Use Apply output for new settings.",
            )
            .absolute(435. * u, 246. * u),
        )
        .child(
            p.label(
                "Stop playback, choose a device, then select Apply output.",
                13.,
                500.,
                p.dim,
            )
            .absolute(30. * u, 296. * u),
        )
        .child(
            p.label(
                if s.lost || s.null {
                    "Retry output uses your saved settings or the system default."
                } else {
                    "Hearing crackles? Try a buffer of 512 samples or more."
                },
                13.,
                500.,
                p.dim,
            )
            .absolute(30. * u, 320. * u),
        )
        .child(
            p.label("DISPLAY", 12., 700., p.accent)
                .absolute(600. * u, 118. * u),
        )
        .child(
            p.control(
                "reduce-motion",
                "Reduce motion",
                155.,
                state.reduced,
                motion,
            )
            .absolute(600. * u, 146. * u),
        )
        .child(
            p.control(
                "overview-pref",
                "Song overview",
                155.,
                !state.hide_overview,
                overview,
            )
            .absolute(765. * u, 146. * u),
        )
        .child(
            p.label(
                format!("Interface density   {}%", (s.ui_zoom * 100.).round() as i32),
                13.,
                650.,
                p.ink,
            )
            .absolute(600. * u, 189. * u),
        )
        .child(
            p.control("zoom-out", "-", 36., false, zoom_out)
                .label("Decrease interface density")
                .absolute(762. * u, 182. * u),
        )
        .child(
            p.control("zoom-in", "+", 36., false, zoom_in)
                .label("Increase interface density")
                .absolute(804. * u, 182. * u),
        )
        .child(
            p.control("zoom-reset", "Reset", 66., false, zoom_reset)
                .label("Reset interface density to 100%")
                .absolute(846. * u, 182. * u),
        )
        .child(
            p.label("ABOUT   /   RizzDAW · Rune preview", 15., 650., p.accent)
                .absolute(600. * u, 230. * u),
        )
        .child(
            p.label(
                "Experimental frontend   ·   MIT or Apache-2.0",
                13.,
                500.,
                p.dim,
            )
            .absolute(600. * u, 263. * u),
        )
        .child(
            p.label(super::commands::shortcut("Ctrl+K   Search tools and shortcuts"), 13., 500., p.dim)
                .absolute(600. * u, 291. * u),
        );
    if s.lost || s.null {
        // The offline guidance is a second line, not a longer first one: a
        // single sentence ran past the panel edge at 1024×640.
        panel = panel.child(
            p.label(
                "You can still edit and export WAV files with output off.",
                13.,
                500.,
                p.dim,
            )
            .absolute(30. * u, 340. * u),
        );
    }
    if let Some(info) = &s.frame {
        let stat = &info.status;
        panel = panel.child(
            p.label(
                format!(
                    "{} samples   /   {:.1}% callback load   /   {} xruns",
                    stat.block_size, stat.callback_load_pct_avg, stat.xrun_count
                ),
                13.,
                500.,
                p.dim,
            )
            .absolute(600. * u, 66. * u),
        );
    }
    panel.child(picker_overlay(s, p, w, h))
}

#[cfg(test)]
mod picker_tests {
    use super::*;
    use crate::score::Score;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn mock_endpoints(n: usize) -> Vec<DeviceInfo> {
        (1..=n)
            .map(|i| DeviceInfo {
                id: format!("mock-{i}"),
                name: format!("Mock endpoint {i:02}"),
                is_default: i == 1,
                sample_rates: vec![44100, 48000],
                default_rate: 48000,
                buffer_range: Some((64, 2048)),
                channels: 2,
            })
            .collect()
    }

    fn settings_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let score = Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(score),
            crate::view,
            (1280., 720.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.update(|s, _| {
            s.switch(crate::Page::Settings);
            s.settings.devices = mock_endpoints(11);
        });
        rt.frame(0.016);
        Ok(rt)
    }

    fn key_tap(rt: &mut Runtime<Studio>, key: Key) {
        let ev = KeyEvent {
            key,
            mods: Mods::default(),
        };
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
    }

    fn a11y_name(rt: &Runtime<Studio>, key: &str) -> Option<String> {
        fn find<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
            if node["key"].as_str() == Some(key) {
                return Some(node);
            }
            node["children"]
                .as_array()?
                .iter()
                .find_map(|child| find(child, key))
        }
        let tree = rt.accessibility_json();
        find(&tree, key).and_then(|node| node["name"].as_str().map(str::to_owned))
    }

    fn rect(rt: &Runtime<Studio>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .map(|element| element.rect)
    }

    #[test]
    fn picker_lists_all_eleven_mock_endpoints_by_name() -> anyhow::Result<()> {
        let mut rt = settings_runtime()?;
        rt.click("output-device");
        rt.frame(0.016);
        assert!(rect(&rt, "output-picker-popup").is_some(), "picker opens");
        assert!(
            rect(&rt, "output-pick-0").is_some(),
            "system default row present"
        );
        for i in 1..=11 {
            assert!(
                rect(&rt, &format!("output-pick-{i}")).is_some(),
                "endpoint row {i} present in the picker"
            );
        }
        Ok(())
    }

    #[test]
    fn direct_output_choices_stage_without_changing_driver() -> anyhow::Result<()> {
        let mut rt = settings_runtime()?;
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("output-current")
                && e.text
                    .as_deref()
                    .is_some_and(|text| text.starts_with("Output off"))
        }));
        let before = (rt.state.null, rt.state.song.ctl.render_rate());
        for key in [
            "output-rate-96000",
            "output-buffer-256",
            "output-buffer-256",
        ] {
            rt.click(key);
            rt.frame(0.016);
        }
        assert_eq!(RATES[rt.state.settings.rate], 96000);
        assert_eq!(BUFFERS[rt.state.settings.buffer], 256);
        assert!(
            a11y_name(&rt, "output-buffer-256")
                .unwrap()
                .contains("2.7 ms")
        );
        assert_eq!(before, (rt.state.null, rt.state.song.ctl.render_rate()));
        Ok(())
    }

    #[test]
    fn picker_click_selects_and_closes_returning_focus() -> anyhow::Result<()> {
        let mut rt = settings_runtime()?;
        rt.click("output-device");
        rt.frame(0.016);
        rt.click("output-pick-7");
        rt.frame(0.016);
        assert_eq!(
            rt.state.settings.selected_row(),
            7,
            "click picks that endpoint"
        );
        assert_eq!(rt.state.settings.sel_id.as_deref(), Some("mock-7"));
        assert!(
            rect(&rt, "output-picker-popup").is_none(),
            "picking closes the popup"
        );
        assert!(
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("output-device"))
                .is_some_and(|e| e.focused),
            "focus returns to the device button"
        );
        Ok(())
    }

    #[test]
    fn picker_escape_and_outside_press_cancel_without_changing() -> anyhow::Result<()> {
        let mut rt = settings_runtime()?;
        rt.update(|s, _| s.settings.select_row(4));
        rt.frame(0.016);
        rt.click("output-device");
        rt.frame(0.016);
        key_tap(&mut rt, Key::Down);
        key_tap(&mut rt, Key::Escape);
        rt.frame(0.016);
        assert_eq!(
            rt.state.settings.selected_row(),
            4,
            "escape cancels the rove"
        );
        assert!(rect(&rt, "output-picker-popup").is_none());
        // Outside press: same cancellation.
        rt.click("output-device");
        rt.frame(0.016);
        key_tap(&mut rt, Key::Down);
        rt.pointer_down(30.0, 600.0);
        rt.pointer_up(30.0, 600.0);
        rt.frame(0.016);
        assert_eq!(rt.state.settings.selected_row(), 4, "outside press cancels");
        assert!(rect(&rt, "output-picker-popup").is_none());
        Ok(())
    }

    #[test]
    fn picker_keyboard_roves_and_enter_picks() -> anyhow::Result<()> {
        let mut rt = settings_runtime()?;
        rt.click("output-device");
        rt.frame(0.016);
        key_tap(&mut rt, Key::Down);
        key_tap(&mut rt, Key::Down);
        key_tap(&mut rt, Key::Enter);
        rt.frame(0.016);
        // Roving starts on the current selection (system default, 0): two
        // downs land on endpoint index 2.
        assert_eq!(
            rt.state.settings.selected_row(),
            2,
            "enter picks the roved row"
        );
        assert!(rect(&rt, "output-picker-popup").is_none());
        Ok(())
    }

    #[test]
    fn missing_device_selection_preserves_request_without_retargeting() -> anyhow::Result<()> {
        let mut rt = settings_runtime()?;
        rt.update(|s, _| s.settings.select_row(9));
        rt.frame(0.016);
        rt.update(|s, _| {
            s.settings.devices.reverse();
            s.settings.resolve();
            assert_eq!(s.settings.selected_row(), 3);
            s.settings.devices = mock_endpoints(3);
            s.settings.resolve();
        });
        rt.frame(0.016);
        assert_eq!(rt.state.settings.sel_id.as_deref(), Some("mock-9"));
        let label = a11y_name(&rt, "output-device");
        assert_eq!(
            label.as_deref(),
            Some("Mock endpoint 09 · not connected"),
            "stale index never names a surviving endpoint, got {label:?}"
        );
        Ok(())
    }

    #[test]
    fn apply_is_refused_while_playing() -> anyhow::Result<()> {
        let mut rt = settings_runtime()?;
        rt.update(|s, _| s.playing = true);
        rt.frame(0.016);
        rt.click("output-apply");
        rt.frame(0.016);
        assert!(
            rt.state.notice.contains("Stop playback"),
            "stopped-apply guard preserved, got: {}",
            rt.state.notice
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score, Studio};
    use rizz_core::ProjectId;

    #[test]
    fn interface_density_adjusts_persists_and_resets() -> anyhow::Result<()> {
        let path = std::env::temp_dir().join(format!("zoom-{}.rizz", ProjectId::new()));
        let file = Controller::create(&path)?;
        let mut s = Studio::new(Score::load(&file, true)?);
        assert!((s.ui_zoom - 1.0).abs() < f32::EPSILON);
        super::zoom_out(&mut s);
        assert!((s.ui_zoom - 0.95).abs() < 0.001, "out steps down");
        assert!(s.layout.dirty, "layout is marked for flushing");
        assert_eq!(s.layout.ui_zoom, Some(0.95));
        super::zoom_in(&mut s);
        super::zoom_in(&mut s);
        assert!((s.ui_zoom - 1.05).abs() < 0.001, "in steps up");
        // The clamp keeps density inside the usable range.
        for _ in 0..40 {
            super::zoom_out(&mut s);
        }
        assert!((s.ui_zoom - 0.5).abs() < f32::EPSILON, "floor at 50%");
        for _ in 0..60 {
            super::zoom_in(&mut s);
        }
        assert!((s.ui_zoom - 2.0).abs() < f32::EPSILON, "ceiling at 200%");
        super::zoom_reset(&mut s);
        assert!((s.ui_zoom - 1.0).abs() < f32::EPSILON);
        // The preference round-trips through layout.json serialization.
        s.layout.ui_zoom = Some(0.55);
        let text = serde_json::to_string(&s.layout)?;
        let back: crate::layout::Layout = serde_json::from_str(&text)?;
        assert_eq!(back.ui_zoom, Some(0.55));
        let _ = std::fs::remove_file(&file);
        Ok(())
    }

    fn device(id: &str, name: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: name.into(),
            is_default: false,
            sample_rates: vec![48000],
            default_rate: 48000,
            buffer_range: None,
            channels: 2,
        }
    }

    fn memory_layout() -> super::super::layout::Layout {
        let mut layout = super::super::layout::Layout::default();
        layout.audio_device_id = Some("id-a".into());
        layout.audio_device_name = Some("Interface A".into());
        layout.audio_sample_rate = Some(96000);
        layout.audio_buffer_size = Some(256);
        layout
    }

    #[test]
    fn seed_request_mirrors_the_remembered_output() {
        let mut state = State::default();
        state.seed_request(&memory_layout());
        assert_eq!(state.sel_id.as_deref(), Some("id-a"));
        assert_eq!(state.sel_name.as_deref(), Some("Interface A"));
        assert_eq!(RATES[state.rate], 96000);
        assert_eq!(BUFFERS[state.buffer], 256);
    }

    #[test]
    fn seed_request_without_memory_is_plain_default() {
        let mut state = State::default();
        state.seed_request(&super::super::layout::Layout::default());
        assert_eq!(state.sel_id, None);
        assert_eq!(state.rate, 0);
        assert_eq!(state.buffer, 0);
    }

    #[test]
    fn resolve_keeps_a_present_device_anchored_by_id() {
        let mut state = State {
            sel_id: Some("id-a".into()),
            sel_name: Some("Interface A".into()),
            devices: vec![device("id-x", "Other"), device("id-a", "Interface A")],
            ..Default::default()
        };
        state.resolve();
        assert_eq!(state.sel_id.as_deref(), Some("id-a"));
        assert_eq!(state.absent, None, "a present device is never synthetic");
        assert_eq!(state.devices.len(), 2, "no synthetic entry is inserted");
    }

    #[test]
    fn resolve_adopts_the_fresh_id_of_a_valid_name() {
        // Re-enumeration can reissue ids (driver update, USB renegotiation):
        // the still-valid name re-anchors the choice onto the fresh id rather
        // than declaring the device missing.
        let mut state = State {
            sel_id: Some("stale-id".into()),
            sel_name: Some("Interface A".into()),
            devices: vec![device("fresh-id", "Interface A")],
            ..Default::default()
        };
        state.resolve();
        assert_eq!(state.sel_id.as_deref(), Some("fresh-id"));
        assert_eq!(state.absent, None);
        assert_eq!(
            state.devices.len(),
            1,
            "a re-anchored device is not missing"
        );
    }

    #[test]
    fn resolve_keeps_the_missing_choice_visible() {
        let mut state = State {
            sel_id: Some("id-gone".into()),
            sel_name: Some("Ghost USB DAC".into()),
            devices: vec![device("id-x", "Other")],
            ..Default::default()
        };
        state.resolve();
        assert_eq!(
            state.absent,
            Some(0),
            "the missing device stays visible as a marked synthetic entry"
        );
        assert_eq!(state.devices[0].id, "id-gone");
        assert_eq!(state.devices[0].name, "Ghost USB DAC");
        assert_eq!(
            state.devices.len(),
            2,
            "the real enumeration is preserved too"
        );
    }

    #[test]
    fn resolve_never_synthesizes_for_system_default() {
        let mut state = State {
            devices: vec![device("id-x", "Other")],
            ..Default::default()
        };
        state.resolve();
        assert_eq!(state.absent, None);
        assert_eq!(state.devices.len(), 1);
    }

    #[test]
    fn cycle_walks_default_then_devices_then_back() {
        let mut state = State {
            devices: vec![device("id-a", "A"), device("id-b", "B")],
            ..Default::default()
        };
        assert_eq!(state.sel_id, None);
        state.cycle();
        assert_eq!(state.sel_id.as_deref(), Some("id-a"));
        state.cycle();
        assert_eq!(state.sel_id.as_deref(), Some("id-b"));
        state.cycle();
        assert_eq!(state.sel_id, None, "the cycle returns to system default");
    }

    #[test]
    fn cycle_without_enumeration_returns_to_default() {
        let mut state = State {
            sel_id: Some("id-gone".into()),
            sel_name: Some("Ghost USB DAC".into()),
            ..Default::default()
        };
        state.cycle();
        assert_eq!(
            state.sel_id, None,
            "without an enumeration the only offer is the system default"
        );
    }

    /// A legacy layout can carry only a device name (no id): the choice is
    /// still real memory, re-anchored by name when the device is present.
    #[test]
    fn resolve_adopts_the_id_of_a_name_only_memory() {
        let mut state = State {
            sel_name: Some("Interface A".into()),
            devices: vec![device("fresh-id", "Interface A")],
            ..Default::default()
        };
        state.resolve();
        assert_eq!(state.sel_id.as_deref(), Some("fresh-id"));
        assert_eq!(state.absent, None);
        assert_eq!(
            state.devices.len(),
            1,
            "a re-anchored device is not missing"
        );
    }

    /// The name-only memory that no longer enumerates stays visible as a
    /// marked absent choice — it must never collapse onto the system default.
    #[test]
    fn resolve_keeps_a_name_only_memory_visible_when_missing() {
        let mut state = State {
            sel_name: Some("Ghost USB DAC".into()),
            devices: vec![device("id-x", "Other")],
            ..Default::default()
        };
        state.resolve();
        assert_eq!(
            state.absent,
            Some(0),
            "the name-only memory stays visible as a marked synthetic entry"
        );
        assert_eq!(state.devices[0].name, "Ghost USB DAC");
        assert_eq!(state.devices.len(), 2);
    }

    /// The fresh-profile retry must probe real hardware — never the silent
    /// driver's guaranteed-success path. `configure_output(None)` selects the
    /// diagnostic `FakeBackend`, which reports success without opening
    /// anything; this regression escaped exactly because no test covered
    /// retry itself. The fixed behavior is one of two honest outcomes: a real
    /// device opens, or the musician is told output is still unavailable.
    #[test]
    fn retry_without_memory_probes_hardware_never_the_silent_driver() -> anyhow::Result<()> {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut studio = Studio::new(crate::Score::load(&source, true)?);
        studio.layout.audio_device_id = None;
        studio.layout.audio_device_name = None;
        studio.layout.audio_sample_rate = None;
        studio.layout.audio_buffer_size = None;
        retry(&mut studio);
        assert!(
            !studio.notice.contains("Silent driver"),
            "a fresh-profile retry must never report success through the silent driver: {}",
            studio.notice
        );
        assert!(
            studio.notice.starts_with("Output still unavailable") || !studio.null,
            "the honest outcome is a real device or an unavailable notice: {}",
            studio.notice
        );
        Ok(())
    }
}
