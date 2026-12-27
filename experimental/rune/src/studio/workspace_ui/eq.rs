//! Interactive log-frequency EQ canvas (UIW09): the response curve is
//! externally supplied dB bins at externally supplied Hz — the module
//! never evaluates the EQ engine itself. Band handles drag in frequency
//! (log-mapped horizontal) and gain (vertical); Q adjusts by Shift+drag
//! or keyboard; numeric entry is the exact alternative. Sample-rate
//! Nyquist guards every write. Absolute typed intents, revision pinning,
//! exactly-once commits — the same contract as cloud/precision.
//! Self-contained behind `EqHost`.

use crate::design::{CAPTION, Tokens};
use crate::fx::eq_plot::{Handle, Plot};
use rune::tok::space::{S1, S2};
use rune::{Cx, El, Key, Phase, col, row, text, text_input};

pub const EQ_MIN_HZ: f32 = 20.0;

#[derive(Clone, Debug, PartialEq)]
pub struct EqBand {
    pub key: String,
    pub label: String,
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
    pub min_gain_db: f32,
    pub max_gain_db: f32,
    pub min_q: f32,
    pub max_q: f32,
    pub editable: bool,
    /// UIW15: when false (high-pass/low-pass style bands) the band has no
    /// gain parameter at all — the vertical axis is honestly locked, the
    /// handle renders pinned at 0 dB with the locked treatment, and no
    /// gain write can be emitted through any input path.
    pub gain_capable: bool,
    /// UIW15: per-band frequency bounds. When absent the model-wide
    /// 20Hz..Nyquist range applies; when present they tighten it — a
    /// high shelf's top bound may sit well below Nyquist. Bounds are
    /// clamps, never rewrites: values outside them cannot be emitted.
    pub min_freq_hz: Option<f32>,
    pub max_freq_hz: Option<f32>,
}

impl EqBand {
    fn handle(&self, drag: Option<&EqDrag>) -> Handle {
        let mut h = Handle {
            hz: self.freq_hz,
            db: self.gain_db,
            q: self.q,
            gain: self.gain_capable,
            editable: self.editable,
        };
        if let Some(d) = drag.filter(|d| d.band == self.key) {
            h.hz = d.freq;
            h.db = d.gain;
            h.q = d.q;
        }
        h
    }

    /// Effective frequency bounds for this band: the tighter of the
    /// band's own bounds and the model-wide range.
    pub fn freq_bounds(&self, model: &EqModel) -> (f32, f32) {
        let lo = self.min_freq_hz.unwrap_or(EQ_MIN_HZ).max(EQ_MIN_HZ);
        let hi = self
            .max_freq_hz
            .unwrap_or_else(|| nyquist(model))
            .min(nyquist(model));
        (lo, hi.max(lo))
    }
}

/// Host-owned EQ truth. `response` is the externally computed magnitude
/// curve as (hz, db) pairs in ascending Hz order — the module draws
/// exactly what is supplied and never synthesizes a spectrum. `sample_rate`
/// guards every frequency write at Nyquist.
#[derive(Clone, Debug, PartialEq)]
pub struct EqModel {
    pub key: String,
    pub bands: Vec<EqBand>,
    pub response: Vec<(f32, f32)>,
    pub sample_rate: f32,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EqUi {
    pub drag: Option<EqDrag>,
    pub selected: Option<String>,
    pub gesture_seq: u64,
    pub entry: Option<String>,
    entry_edit: rune::TextEdit,
    pub entry_error: Option<String>,
    /// Revision captured at BeginEntry (UIW16) — see precision.rs.
    pub entry_revision: Option<u64>,
}

impl EqUi {
    pub fn entry_edit_mut(&mut self) -> &mut rune::TextEdit {
        &mut self.entry_edit
    }
    pub fn entry_edit(&self) -> &rune::TextEdit {
        &self.entry_edit
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqParam {
    Freq,
    Gain,
    Q,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EqDrag {
    pub band: String,
    pub revision: u64,
    pub gesture_id: u64,
    pub start_freq: f32,
    pub start_gain: f32,
    pub start_q: f32,
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
    /// Shift at press time: vertical travel adjusts Q instead of gain.
    pub q_mode: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EqAction {
    Begin {
        band: String,
        revision: u64,
        q_mode: bool,
    },
    /// Preview in absolute units — the view has already converted pixels.
    Update {
        band: String,
        freq_hz: f32,
        vertical: f32,
    },
    End {
        band: String,
    },
    Cancel {
        band: String,
    },
    /// Absolute keyboard/exact-value set. `value` is in the parameter's
    /// own units (Hz, dB, or ratio).
    Set {
        band: String,
        param: EqParam,
        value: f32,
        revision: u64,
    },
    BeginEntry {
        band: String,
        seed: String,
    },
    CommitEntry,
    CancelEntry,
    /// The entry input lost focus (UIW16) — cancels, never commits.
    EntryFocusLost,
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq)]
pub enum EqIntent {
    BeginGesture {
        band: String,
        gesture_id: u64,
    },
    SetFreq {
        band: String,
        hz: f32,
        gesture_id: u64,
    },
    SetGain {
        band: String,
        db: f32,
        gesture_id: u64,
    },
    SetQ {
        band: String,
        q: f32,
        gesture_id: u64,
    },
    EndGesture {
        band: String,
        gesture_id: u64,
    },
}

pub trait EqHost {
    fn eq_ui(&self) -> &EqUi;
    fn eq_ui_mut(&mut self) -> &mut EqUi;
    fn eq_model(&self, key: &str) -> Option<&EqModel>;
    fn eq_preview(&self, drag: &EqDrag) -> Option<&[(f32, f32)]>;
    fn emit_eq(&mut self, intent: EqIntent);
}

fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { lo }
}

fn nyquist(model: &EqModel) -> f32 {
    model.sample_rate / 2.0
}

fn clamp_freq(model: &EqModel, hz: f32) -> f32 {
    clampf(hz, EQ_MIN_HZ, nyquist(model))
}

fn clamp_freq_band(model: &EqModel, band: &EqBand, hz: f32) -> f32 {
    let (lo, hi) = band.freq_bounds(model);
    clampf(hz, lo, hi)
}

fn clamp_freq_band_direct<S: EqHost>(s: &S, band: &str, hz: f32) -> f32 {
    let model_key = band.split(':').next().unwrap_or(band);
    let Some(model) = s.eq_model(model_key) else {
        return hz;
    };
    let Some(b) = model.bands.iter().find(|b| b.key == band) else {
        return clamp_freq(model, hz);
    };
    clamp_freq_band(model, b, hz)
}

fn seq_intents(band: &str, id: u64, values: Vec<EqIntent>) -> Vec<EqIntent> {
    let mut out = vec![EqIntent::BeginGesture {
        band: band.to_owned(),
        gesture_id: id,
    }];
    out.extend(values);
    out.push(EqIntent::EndGesture {
        band: band.to_owned(),
        gesture_id: id,
    });
    out
}

pub fn reduce<S: EqHost>(s: &mut S, action: EqAction) -> Vec<EqIntent> {
    match action {
        EqAction::Begin {
            band,
            revision,
            q_mode,
        } => {
            // Band keys carry the model key as their `model:band` prefix;
            // find_band resolves both sides.
            let Some((model_rev, b)) = find_band(s, &band) else {
                return vec![];
            };
            if model_rev != revision {
                return vec![];
            }
            let ui = s.eq_ui_mut();
            ui.selected = Some(band.clone());
            if !b.editable {
                return vec![];
            }
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            ui.drag = Some(EqDrag {
                band: band.clone(),
                revision,
                gesture_id: id,
                start_freq: b.freq_hz,
                start_gain: b.gain_db,
                start_q: b.q,
                freq: b.freq_hz,
                gain: b.gain_db,
                q: b.q,
                q_mode,
            });
            vec![EqIntent::BeginGesture {
                band,
                gesture_id: id,
            }]
        }
        EqAction::Update {
            band,
            freq_hz,
            vertical,
        } => {
            let Some(d) = s.eq_ui().drag.as_ref().filter(|d| d.band == band) else {
                return vec![];
            };
            let Some((_, b)) = find_band(s, &band).filter(|(r, b)| *r == d.revision && b.editable)
            else {
                s.eq_ui_mut().drag = None;
                return vec![];
            };
            if !freq_hz.is_finite() || !vertical.is_finite() {
                return vec![];
            }
            let freq_clamped = clamp_freq_band_direct(s, &band, freq_hz);
            let drag = s.eq_ui_mut().drag.as_mut().expect("checked above");
            drag.freq = freq_clamped;
            if drag.q_mode {
                drag.q = vertical.clamp(b.min_q, b.max_q);
            } else if b.gain_capable {
                drag.gain = vertical.clamp(b.min_gain_db, b.max_gain_db);
            }
            // UIW15: when the band has no gain parameter the vertical
            // write is simply never stored — the drag ends with the exact
            // start gain, so End emits no gain write.
            vec![]
        }
        EqAction::End { band } => {
            let drag = s.eq_ui_mut().drag.take();
            let Some(drag) = drag else {
                return vec![];
            };
            if drag.band != band {
                return vec![];
            }
            let Some((rev, b)) = find_band(s, &band) else {
                return vec![];
            };
            if rev != drag.revision || !b.editable {
                return vec![];
            }
            let id = drag.gesture_id;
            let mut values = vec![];
            if (drag.freq - b.freq_hz).abs() > f32::EPSILON {
                values.push(EqIntent::SetFreq {
                    band: band.clone(),
                    hz: drag.freq,
                    gesture_id: id,
                });
            }
            if drag.q_mode {
                if (drag.q - b.q).abs() > f32::EPSILON {
                    values.push(EqIntent::SetQ {
                        band: band.clone(),
                        q: drag.q,
                        gesture_id: id,
                    });
                }
            } else if (drag.gain - b.gain_db).abs() > f32::EPSILON {
                values.push(EqIntent::SetGain {
                    band: band.clone(),
                    db: drag.gain,
                    gesture_id: id,
                });
            }
            if values.is_empty() {
                // No-op drag: End still closes the Begin the host saw.
                return vec![EqIntent::EndGesture {
                    band,
                    gesture_id: id,
                }];
            }
            let mut out = values;
            out.push(EqIntent::EndGesture {
                band,
                gesture_id: id,
            });
            out
        }
        EqAction::Cancel { band } => {
            if let Some(drag) = s.eq_ui_mut().drag.take_if(|d| d.band == band) {
                return vec![EqIntent::EndGesture {
                    band,
                    gesture_id: drag.gesture_id,
                }];
            }
            vec![]
        }
        EqAction::Set {
            band,
            param,
            value,
            revision,
        } => {
            let Some((rev, b)) = find_band(s, &band) else {
                return vec![];
            };
            if rev != revision || !b.editable || !value.is_finite() {
                return vec![];
            }
            let ui = s.eq_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            // UIW15 honesty: a band with no gain parameter refuses gain
            // writes entirely — no clamping a write the band doesn't have.
            if param == EqParam::Gain && !b.gain_capable {
                return vec![];
            }
            let intent = match param {
                EqParam::Freq => EqIntent::SetFreq {
                    band: band.clone(),
                    hz: clamp_freq_band_direct(s, &band, value),
                    gesture_id: id,
                },
                EqParam::Gain => EqIntent::SetGain {
                    band: band.clone(),
                    db: clampf(value, b.min_gain_db, b.max_gain_db),
                    gesture_id: id,
                },
                EqParam::Q => EqIntent::SetQ {
                    band: band.clone(),
                    q: clampf(value, b.min_q, b.max_q),
                    gesture_id: id,
                },
            };
            seq_intents(&band, id, vec![intent])
        }
        EqAction::BeginEntry { band, seed } => {
            let Some((revision, _)) = find_band(s, &band).filter(|(_, b)| b.editable) else {
                return vec![];
            };
            let ui = s.eq_ui_mut();
            ui.selected = Some(band.clone());
            ui.entry = Some(band);
            ui.entry_revision = Some(revision);
            ui.entry_error = None;
            ui.entry_edit.replace_text(&seed);
            vec![]
        }
        EqAction::CommitEntry => {
            let band = match s.eq_ui().entry.clone() {
                Some(b) => b,
                None => return vec![],
            };
            let text = s.eq_ui().entry_edit.text.clone();
            let captured = s.eq_ui().entry_revision;
            let Some((rev_now, b)) = find_band(s, &band) else {
                return vec![];
            };
            // UIW16 invalidation: target changed underneath the edit —
            // close honestly, write nothing.
            if captured != Some(rev_now) || !b.editable {
                let ui = s.eq_ui_mut();
                ui.entry = None;
                ui.entry_revision = None;
                ui.entry_error = Some("target changed while editing — entry discarded".to_owned());
                return vec![];
            }
            // Exact entry sets the frequency in Hz (the musician-facing
            // primary); gain/Q use keyboard or drag.
            let trimmed = text.trim();
            let trimmed = trimmed.strip_suffix("Hz").unwrap_or(trimmed).trim_end();
            let value: Result<f32, _> = trimmed.parse();
            let Some(model) = find_model(s, &band) else {
                return vec![];
            };
            let (lo, hi) = b.freq_bounds(model);
            match value {
                Ok(v) if v.is_finite() && (lo..=hi).contains(&v) => {
                    let ui = s.eq_ui_mut();
                    ui.entry = None;
                    ui.entry_revision = None;
                    ui.entry_error = None;
                    ui.gesture_seq += 1;
                    let id = ui.gesture_seq;
                    seq_intents(
                        &band,
                        id,
                        vec![EqIntent::SetFreq {
                            band: band.clone(),
                            hz: v,
                            gesture_id: id,
                        }],
                    )
                }
                _ => {
                    let msg = match value {
                        Ok(v) => format!("{v} out of range {lo}..={hi}"),
                        Err(_) => format!("\"{trimmed}\" is not a frequency in Hz"),
                    };
                    s.eq_ui_mut().entry_error = Some(msg);
                    vec![]
                }
            }
        }
        EqAction::CancelEntry => {
            let ui = s.eq_ui_mut();
            ui.entry = None;
            ui.entry_revision = None;
            ui.entry_error = None;
            vec![]
        }
        EqAction::EntryFocusLost => {
            reduce(s, EqAction::CancelEntry)
        }
    }
}

/// Find a band inside any supplied model; returns (model revision, band).
fn find_band<S: EqHost>(s: &S, band: &str) -> Option<(u64, EqBand)> {
    // Hosts expose models keyed by model key; bands are unique by `key`
    // within a model. The trait exposes single-model lookup — scan the
    // bands of every model the host can name. For the harness contract
    // there is exactly one model whose key prefixes the band key.
    let model_key = band.split(':').next()?;
    let model = s.eq_model(model_key)?;
    model
        .bands
        .iter()
        .find(|b| b.key == band)
        .cloned()
        .map(|b| (model.revision, b))
}

fn find_model<'a, S: EqHost>(s: &'a S, band: &str) -> Option<&'a EqModel> {
    let model_key = band.split(':').next()?;
    s.eq_model(model_key)
}

pub fn dispatch_eq<S: EqHost>(s: &mut S, action: EqAction) {
    for intent in reduce(s, action) {
        s.emit_eq(intent);
    }
}

/// Responsive canvas size (UIW14). The frequency/gain mappings are
/// normalized 0..1 and therefore resolution-independent — the size only
/// scales rendering and pointer hit geometry, never the parameter math.
/// Additive: `view` keeps the minimum size exactly; `view_sized` opts in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqSize {
    pub width: f32,
    pub height: f32,
}

impl EqSize {
    /// 480×200 — the contract minimum, and the default.
    pub const MINIMUM: Self = Self { width: 480.0, height: 200.0 };
    /// 840×260 — the standard target.
    pub const TARGET: Self = Self { width: 840.0, height: 260.0 };
    /// 1200×360 — expanded.
    pub const EXPANDED: Self = Self { width: 1200.0, height: 360.0 };
}

impl Default for EqSize {
    fn default() -> Self {
        Self::MINIMUM
    }
}

pub fn view<S: EqHost + 'static>(s: &S, cx: &mut Cx<S>, t: Tokens, model: &EqModel) -> El {
    view_sized(s, cx, t, model, EqSize::MINIMUM)
}

/// Sized variant (UIW14): identical interaction contract at any size.
pub fn view_sized<S: EqHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &EqModel,
    size: EqSize,
) -> El {
    let key = format!("wui-eq-{}", model.key);
    if model.response.is_empty() {
        return col()
            .key(format!("{key}-empty"))
            .role("note")
            .label("No EQ response data")
            .child(
                text("No response data supplied — the EQ display is unavailable.")
                    .font(CAPTION)
                    .color(t.secondary),
            );
    }
    if model.sample_rate <= 2. * EQ_MIN_HZ || !model.sample_rate.is_finite() {
        return col()
            .key(format!("{key}-invalid"))
            .role("alert")
            .label("Invalid sample rate")
            .child(
                text("Invalid sample rate supplied — the EQ display is unavailable.")
                    .font(CAPTION)
                    .color(t.danger),
            );
    }
    let state = s.eq_ui();
    let drag = state.drag.as_ref();
    let plot = Plot::new(size.width, size.height, model.sample_rate);
    let handles: Vec<_> = model.bands.iter().map(|b| b.handle(drag)).collect();
    let selected = model
        .bands
        .iter()
        .position(|b| state.selected.as_ref() == Some(&b.key));
    let response = drag
        .and_then(|d| s.eq_preview(d))
        .unwrap_or(&model.response);
    let revision = model.revision;
    let mkey = model.key.clone();

    let mut root = col()
        .key(key.clone())
        .role("group")
        .label("Equalizer")
        .gap(S1);

    let surface = plot
        .draw(
            &format!("{key}-surface"),
            response,
            &handles,
            selected,
            t.text,
            t.accent,
        )
        .label("Equalizer static response")
        .on_drag(move |s: &mut S, d: &mut rune::Drag, tx| {
            tx.instant();
            match d.phase {
                Phase::Down => {
                    if let Some(i) = plot.hit(&handles, selected, d.x, d.y)
                        && let Some(model) = s.eq_model(&mkey).filter(|m| m.revision == revision)
                        && let Some(b) = model.bands.get(i)
                    {
                        let band = b.key.clone();
                        d.set_data_xy([d.x, d.y]);
                        tx.focus(format!("wui-eq-{mkey}-band-{band}"), false);
                        dispatch_eq(
                            s,
                            EqAction::Begin {
                                band,
                                revision,
                                q_mode: d.press_mods().shift,
                            },
                        );
                    }
                }
                Phase::Move => {
                    if let Some(drag) = s.eq_ui().drag.as_ref()
                        && let Some(model) = s.eq_model(&mkey)
                        && let Some(b) = model.bands.iter().find(|b| b.key == drag.band)
                    {
                        let [x, y] = d.data_xy();
                        let next = plot.moved(b.handle(None), d.x - x, d.y - y, drag.q_mode);
                        let update = EqAction::Update {
                            band: drag.band.clone(),
                            freq_hz: next.hz,
                            vertical: if drag.q_mode { next.q } else { next.db },
                        };
                        dispatch_eq(s, update);
                    }
                }
                Phase::Up => {
                    let band = s.eq_ui().drag.as_ref().map(|d| d.band.clone());
                    if let Some(band) = band {
                        if d.cancelled() {
                            dispatch_eq(s, EqAction::Cancel { band });
                        } else {
                            dispatch_eq(s, EqAction::End { band });
                        }
                    }
                }
            }
        });
    root = root.child(surface);

    // Numeric alternative: one focusable row per band with exact entry
    // plus keyboard nudges. Arrows move frequency in exact octaves/12
    // semitone steps, up/down gain in 0.5 dB, Q with Page Up/Down.
    // Responsive readout wrapping (UIW14/RW6): bands flow into rows of
    // `per_row` columns chosen from the canvas width — at 950pt four per
    // row (4×2 for eight bands), at minimum width two per row — so no
    // readout ever truncates off-canvas at any contracted size.
    let per_row = (size.width / 220.0).floor().max(1.0) as usize;
    let mut bands_row = col().key(format!("{key}-bands")).gap(S1);
    let mut current_row = row().gap(S2);
    let mut in_row = 0usize;
    for (i, band) in model.bands.iter().enumerate() {
        if in_row == per_row {
            bands_row = bands_row.child(current_row);
            current_row = row().gap(S2);
            in_row = 0;
        }
        in_row += 1;
        let bkey = band.key.clone();
        let bkey2 = band.key.clone();
        let entering = state.entry.as_deref() == Some(band.key.as_str());
        let focus_key = band.key.clone();
        let target = format!("{key}-band-{}", band.key);
        let h = band.handle(drag);
        let freq = h.hz;
        let (lo, hi) = band.freq_bounds(model);
        let gain = if h.gain {
            format!("{:+.1}", h.db)
        } else {
            "—".into()
        };
        let label = format!("{} {freq:.1} Hz {gain} dB Q{:.2}", band.label, h.q);
        let color = if selected == Some(i) {
            t.accent
        } else if h.editable {
            t.text
        } else {
            t.secondary
        };
        let mut band_col = col()
            .key(target.clone())
            .role("slider")
            .label(format!("{} frequency", band.label))
            .a11y_value(label.clone())
            .range_value(freq as f64, lo as f64, hi as f64)
            .focusable(true)
            .on_focus_change(move |s: &mut S, focused, tx| {
                if focused && find_band(s, &focus_key).is_some_and(|(r, _)| r == revision) {
                    s.eq_ui_mut().selected = Some(focus_key.clone());
                    tx.scroll_into_view(target.clone());
                    tx.instant();
                }
            })
            .on_key_preview(move |s: &mut S, ev, tx| {
                if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                    return false;
                }
                // While exact entry is open the text input owns every key —
                // the preview must not re-open or swallow Enter before the
                // input's own submit sees it.
                if s.eq_ui().entry.is_some() {
                    return false;
                }
                let semitone = ev.mods.shift;
                let ratio = if semitone {
                    2.0_f32.powf(1.0 / 12.0)
                } else {
                    2.0
                };
                match ev.key {
                    Key::Right => {
                        let Some((_, b)) = find_band(s, &bkey) else { return false };
                        dispatch_eq(s, EqAction::Set {
                            band: bkey.clone(),
                            param: EqParam::Freq,
                            value: clamp_freq_key(s, &bkey, b.freq_hz * ratio),
                            revision,
                        });
                        true
                    }
                    Key::Left => {
                        let Some((_, b)) = find_band(s, &bkey) else { return false };
                        dispatch_eq(s, EqAction::Set {
                            band: bkey.clone(),
                            param: EqParam::Freq,
                            value: clamp_freq_key(s, &bkey, b.freq_hz / ratio),
                            revision,
                        });
                        true
                    }
                    Key::Up => {
                        let Some((_, b)) = find_band(s, &bkey) else { return false };
                        dispatch_eq(s, EqAction::Set {
                            band: bkey.clone(),
                            param: EqParam::Gain,
                            value: b.gain_db + 0.5,
                            revision,
                        });
                        true
                    }
                    Key::Down => {
                        let Some((_, b)) = find_band(s, &bkey) else { return false };
                        dispatch_eq(s, EqAction::Set {
                            band: bkey.clone(),
                            param: EqParam::Gain,
                            value: b.gain_db - 0.5,
                            revision,
                        });
                        true
                    }
                    Key::PageUp => {
                        let Some((_, b)) = find_band(s, &bkey) else { return false };
                        dispatch_eq(s, EqAction::Set {
                            band: bkey.clone(),
                            param: EqParam::Q,
                            value: b.q * 1.1,
                            revision,
                        });
                        true
                    }
                    Key::PageDown => {
                        let Some((_, b)) = find_band(s, &bkey) else { return false };
                        dispatch_eq(s, EqAction::Set {
                            band: bkey.clone(),
                            param: EqParam::Q,
                            value: b.q / 1.1,
                            revision,
                        });
                        true
                    }
                    Key::Enter => {
                        dispatch_eq(s, EqAction::BeginEntry {
                            band: bkey.clone(),
                            seed: String::new(),
                        });
                        tx.focus(format!("wui-eq-entry-{bkey}"), true);
                        tx.instant();
                        true
                    }
                    Key::Escape => {
                        dispatch_eq(s, EqAction::Cancel { band: bkey.clone() });
                        true
                    }
                    _ => false,
                }
            })
            .child(text(label).font(CAPTION).color(color));
        if entering {
            let ui = s.eq_ui();
            let entry_key = format!("wui-eq-entry-{bkey2}");
            let field = text_input(ui.entry_edit(), CAPTION)
                .key(entry_key.clone())
                .label("exact frequency Hz")
                .single_line()
                .autofocus()
                .h(24.0)
                .on_edit(|s: &mut S| s.eq_ui_mut().entry_edit_mut())
                .on_submit(move |s: &mut S, _tx| {
                    dispatch_eq(s, EqAction::CommitEntry);
                })
                .on_input_key(move |s: &mut S, event, _tx| match event.key {
                    Key::Escape => {
                        dispatch_eq(s, EqAction::CancelEntry);
                        true
                    }
                    _ => false,
                })
                .on_focus_change(move |s: &mut S, focused, tx| {
                    if focused {
                        tx.scroll_into_view(entry_key.clone());
                    } else {
                        dispatch_eq(s, EqAction::EntryFocusLost);
                    }
                });
            band_col = band_col.child(field);
            if let Some(error) = &state.entry_error {
                band_col = band_col.child(
                    text(error.clone())
                        .font(CAPTION)
                        .color(t.danger)
                        .key(format!("wui-eq-error-{bkey2}"))
                        .role("alert"),
                );
            }
        }
        current_row = current_row.child(band_col);
    }
    if in_row > 0 {
        bands_row = bands_row.child(current_row);
    }
    root = root.child(bands_row);
    let _ = S1;
    root
}


fn clamp_freq_key<S: EqHost>(s: &S, band: &str, hz: f32) -> f32 {
    find_model(s, band).map(|m| clamp_freq(m, hz)).unwrap_or(hz)
}
