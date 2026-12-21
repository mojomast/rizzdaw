//! Local visualizations, completely separate from the render plan.
use super::Draft;
use rizz_dsp::{
    forge::{
        Seed,
        env::{Adsr, Env, Envelope, Retrigger},
        filter::{Filter, FilterParams, Mode, Zdf},
        recipes,
        tables::CYCLE,
    },
    motion::{
        division::Division,
        lfo::{Clock, Lfo, LfoParams, Modulator, Origin, Rate, Shape},
    },
};
use serde::Serialize;

pub struct Frames {
    pub name: &'static str,
    frames: Vec<[f32; CYCLE]>,
}
impl Frames {
    /// Build on a worker. Cache all frames so movement never rebuilds the recipe.
    pub fn build(recipe: &'static recipes::Recipe) -> Self {
        Self {
            name: recipe.name,
            frames: recipe.frames(),
        }
    }
    /// Canonical baked frame count. Position interpolates adjacent frames;
    /// hosts may use this for frame-axis metadata without inspecting recipes.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn samples(&self, position: f32) -> Vec<f32> {
        let last = self.frames.len() - 1;
        let x = position.clamp(0., 1.) * last as f32;
        let first = x as usize;
        let a = &self.frames[first];
        let b = &self.frames[(first + 1).min(last)];
        (0..CYCLE)
            .map(|i| a[i] + x.fract() * (b[i] - a[i]))
            .collect()
    }
}

/// Descriptor-backed ADSR settings for one envelope, read in physical units.
#[derive(PartialEq, Clone)]
pub struct EnvelopeShape {
    pub attack_s: f32,
    pub decay_s: f32,
    pub sustain: f32,
    pub release_s: f32,
    pub curves: [f32; 3],
    pub retrigger: Retrigger,
}

impl EnvelopeShape {
    /// Fixed visual hold time between decay and release. Hosts may draw the
    /// same normalized samples against their own time axis.
    pub const PREVIEW_HOLD_S: f32 = 0.25;
    const PREVIEW_RATE: u32 = 1200;

    /// Total continuous seconds spanned by the canonical preview. Direct
    /// manipulation uses this scale to convert horizontal travel into time
    /// deltas; it is display geometry, not render-plan state.
    pub fn preview_total_seconds(&self) -> f32 {
        (self.attack_s + self.decay_s + Self::PREVIEW_HOLD_S + self.release_s).max(f32::EPSILON)
    }

    pub fn read(d: &Draft, n: usize) -> Self {
        let plain = |key: &str| d.plain(&format!("env{n}.{key}")).unwrap_or_default() as f32;
        let retrigger = match d
            .value(&format!("env{n}.retrigger"))
            .as_ref()
            .and_then(|value| value.as_str())
        {
            Some("legato") => Retrigger::Legato,
            Some("reset-to-zero") => Retrigger::ResetToZero,
            _ => Retrigger::Restart,
        };
        Self {
            attack_s: plain("attack"),
            decay_s: plain("decay"),
            sustain: plain("sustain"),
            release_s: plain("release"),
            curves: [
                plain("attack_curve"),
                plain("decay_curve"),
                plain("release_curve"),
            ],
            retrigger,
        }
    }

    fn params(&self) -> Adsr {
        Adsr {
            attack_s: self.attack_s,
            decay_s: self.decay_s,
            sustain: self.sustain,
            release_s: self.release_s,
            curves: self.curves,
        }
    }

    /// Render a gate-on/hold/gate-off preview through the canonical Forge
    /// envelope processor. This is analysis only; no envelope state or render
    /// plan is shared with audio.
    pub fn samples(&self, points: usize) -> Vec<f32> {
        if points < 2 {
            return Vec::new();
        }
        let frames = |seconds: f32| {
            (f64::from(seconds) * f64::from(Self::PREVIEW_RATE))
                .round()
                .max(0.) as usize
        };
        let gate_off = frames(self.attack_s) + frames(self.decay_s) + frames(Self::PREVIEW_HOLD_S);
        let total = (gate_off + frames(self.release_s)).max(2);
        let mut env = Env::default();
        env.gate_on(Retrigger::Restart);
        let params = self.params();
        let mut raw = Vec::with_capacity(total);
        for frame in 0..total {
            if frame == gate_off {
                env.gate_off();
            }
            raw.push(env.next(params, Self::PREVIEW_RATE));
        }
        let last = raw.len() - 1;
        (0..points)
            .map(|i| {
                if i == points - 1 {
                    return raw[last];
                }
                let start = i * last / (points - 1);
                let end = ((i + 1) * last / (points - 1)).max(start);
                raw[start..=end].iter().copied().fold(raw[start], f32::max)
            })
            .collect()
    }
}

/// Musical span of the canonical periodic LFO waveform preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LfoWaveformCycleSpan {
    /// Visible cycle count after the fixed two-bar span cap, snapped to
    /// nanocycle precision for deterministic host presentation metadata.
    pub cycles: f64,
    /// Canonical computed tick span used to render the waveform.
    pub span_ticks: f64,
}

/// Descriptor-backed LFO settings for a two-bar visual preview. Rendering uses
/// the canonical DSP modulator; this analysis owns no render-plan state.
pub struct LfoShape {
    params: LfoParams,
    pattern_active: bool,
}

impl LfoShape {
    const PREVIEW_BARS: f64 = 2.;
    const MAX_PREVIEW_CYCLES: f64 = 8.;
    const TICKS_PER_BAR: f64 = 4. * 960.;

    pub fn read(d: &Draft, n: usize) -> Option<Self> {
        let prefix = format!("lfo{n}");
        let key = |suffix: &str| format!("{prefix}.{suffix}");
        let plain = |suffix: &str| d.plain(&key(suffix)).unwrap_or_default();
        let text = |suffix: &str| {
            d.value(&key(suffix))
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default()
        };
        let shape = match text("shape").as_str() {
            "sine" => Shape::Sine,
            "triangle" => Shape::Triangle,
            "saw-up" => Shape::SawUp,
            "saw-down" => Shape::SawDown,
            "square" => Shape::Square,
            "pulse" => Shape::Pulse,
            "hold" => Shape::Hold,
            "smooth-random" => Shape::SmoothRandom,
            "steps" => Shape::Steps,
            _ => return None,
        };
        let sync = text("sync");
        let rate = if sync == "free" {
            Rate::FreeHz(plain("rate"))
        } else {
            Rate::Sync(sync.parse().ok()?)
        };
        let origin = match text("origin").as_str() {
            "transport" => Origin::Transport,
            "note" => Origin::Note,
            "free" => Origin::Free,
            _ => return None,
        };
        let mut steps = [(0., 0.); 32];
        for (i, step) in steps.iter_mut().enumerate() {
            step.0 = plain(&format!("step.{}.value", i + 1)) as f32;
            step.1 = plain(&format!("step.{}.glide", i + 1)) as f32;
        }
        Some(Self {
            params: LfoParams {
                shape,
                rate,
                fine: plain("fine"),
                phase_deg: plain("phase"),
                origin,
                delay_bars: plain("delay"),
                fade_bars: plain("fade"),
                bipolar: d.value(&key("bipolar"))?.as_bool()?,
                width: plain("width") as f32,
                steps,
                count: d
                    .value(&key("count"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(2)
                    .clamp(2, 32) as u8,
            },
            pattern_active: !d.patch()["set"][key("pattern")].is_null(),
        })
    }

    /// Visible cycle count and musical span used by [`Self::waveform`]. The
    /// requested count is capped at eight for fast rates and reduced for step
    /// shapes when needed to preserve at least one sample interval per
    /// programmed step; the fixed two-bar span can further reduce slow-rate
    /// cycles, and this method reports the visible count after that cap.
    pub fn waveform_cycle_span(&self, points: usize) -> Option<LfoWaveformCycleSpan> {
        if self.pattern_active || points < 2 {
            return None;
        }
        let period = self.params.rate.period_ticks(120.);
        let fine = self.params.fine.clamp(0.5, 2.);
        let requested_cycles = if matches!(self.params.shape, Shape::Steps) {
            let count = f64::from(self.params.count.clamp(2, 32));
            ((points - 1) as f64 / count)
                .floor()
                .clamp(1., Self::MAX_PREVIEW_CYCLES)
        } else {
            Self::MAX_PREVIEW_CYCLES
        };
        let span_ticks =
            (requested_cycles * period / fine).min(Self::PREVIEW_BARS * Self::TICKS_PER_BAR);
        let snap = |value: f64| (value * 1e9).round() / 1e9;
        let cycles = snap(span_ticks * fine / period);
        Some(LfoWaveformCycleSpan { cycles, span_ticks })
    }

    /// Periodic waveform at 120 BPM through the canonical LFO, shortened to
    /// at most eight cycles for fast rates so the plotted shape is not
    /// aliased. Step shapes use fewer cycles when needed to keep at least one
    /// sample interval per programmed step. Delay and fade are shown
    /// separately by [`Self::gate`]. A structural rate pattern changes phase
    /// in ways this fixed musical preview does not own, so it is hidden
    /// rather than approximated.
    pub fn waveform(&self, points: usize) -> Option<Vec<f32>> {
        let span = self.waveform_cycle_span(points)?.span_ticks;
        let mut params = self.params.clone();
        params.delay_bars = 0.;
        params.fade_bars = 0.;
        Some(
            (0..points)
                .map(|i| Lfo::value(Self::clock(span * i as f64 / (points - 1) as f64), &params))
                .collect(),
        )
    }

    /// Canonical delay/fade depth over the activation window. The gate is
    /// independent of waveform rate, so its fixed musical span does not alias.
    pub fn gate(&self, points: usize) -> Option<Vec<f32>> {
        if points < 2 {
            return None;
        }
        let activation = (self.params.delay_bars + self.params.fade_bars + 0.5).max(0.5);
        let span = activation * Self::TICKS_PER_BAR;
        Some(
            (0..points)
                .map(|i| {
                    Lfo::depth_gate(
                        Self::clock(span * i as f64 / (points - 1) as f64),
                        &self.params,
                        0.,
                        120.,
                    ) as f32
                })
                .collect(),
        )
    }

    pub fn has_gate_motion(&self) -> bool {
        self.params.delay_bars > 0. || self.params.fade_bars > 0.
    }

    fn clock(tick: f64) -> Clock {
        Clock {
            tick,
            frame: None,
            pattern: None,
            bpm: 120.,
            voice_start: 0,
            seed: Seed {
                note_tick: 0,
                key: 60,
            },
        }
    }
}

/// Structural, canonical view of one LFO rate pattern. This describes the
/// repeating musical sequence without approximating its modulation waveform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatePatternShape {
    pub continuous: bool,
    pub steps: Vec<RatePatternStepView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatePatternStepView {
    pub length: String,
    pub length_ticks: i64,
    pub rate: String,
}

impl RatePatternShape {
    /// Read a valid pattern from the current patch. Malformed or absent
    /// patterns return `None`; `Draft::pattern` is the canonical write path.
    pub fn read(d: &Draft, n: usize) -> Option<Self> {
        let pattern = d.patch()["set"].get(format!("lfo{n}.pattern"))?;
        if pattern.is_null() {
            return None;
        }
        let continuous = match pattern.get("mode").and_then(|mode| mode.as_str()) {
            None | Some("reset") => false,
            Some("continuous") => true,
            _ => return None,
        };
        let steps = pattern["steps"]
            .as_array()?
            .iter()
            .map(|step| {
                let length = step["length"].as_str()?;
                let length_ticks = length.parse::<Division>().ok()?.ticks();
                let rate = step["rate"].as_str()?;
                if rate != "hold" && rate.parse::<Division>().is_err() {
                    return None;
                }
                Some(RatePatternStepView {
                    length: length.into(),
                    length_ticks,
                    rate: rate.into(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        (!steps.is_empty()).then_some(Self { continuous, steps })
    }

    pub fn total_ticks(&self) -> i64 {
        self.steps.iter().map(|step| step.length_ticks).sum()
    }

    pub fn mode_label(&self) -> &'static str {
        if self.continuous {
            "continuous"
        } else {
            "reset"
        }
    }
}

#[derive(PartialEq, Clone)]
pub struct Response {
    mode: String,
    cascade: bool,
    negative: bool,
    cutoff: f32,
    resonance: f32,
    drive: f32,
    vowel: f32,
}

/// Canonical frequency-response samples plus truthful gain metadata.
///
/// `samples` remain normalized to the visible ±36 dB plot range. `peak_db`
/// is the unclamped maximum gain of that same analysis so hosts
/// can report extreme cascade gain truthfully instead of treating the plot's
/// visual clamp as the DSP limit. This is analysis-only UI state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResponseCurve {
    pub samples: Vec<f32>,
    pub peak_db: Option<f32>,
    pub peak_x: Option<f32>,
    pub positive_peak_clamped: bool,
}

impl Response {
    /// Canonical response-curve sample count.
    pub const POINTS: usize = 128;
    /// Canonical logarithmic frequency-axis endpoints.
    pub const MIN_HZ: f64 = 20.;
    pub const MAX_HZ: f64 = 20_000.;
    /// Canonical analysis rate and normalized gain span in decibels.
    pub const RATE: u32 = 48_000;
    pub const RANGE_DB: f64 = 36.;

    pub fn read(d: &Draft, n: usize) -> Self {
        let control = |k: &str| d.value(&format!("filter{n}.{k}")).unwrap_or_default();
        let plain = |k: &str| d.plain(&format!("filter{n}.{k}")).unwrap_or_default() as f32;
        Self {
            mode: control("mode").as_str().unwrap_or("off").into(),
            cascade: control("cascade") == true,
            negative: control("negative") == true,
            cutoff: plain("cutoff"),
            resonance: plain("resonance"),
            drive: plain("drive"),
            vowel: plain("vowel"),
        }
    }
    /// Normalized position of a frequency on the canonical response axis.
    /// The filter cutoff descriptor uses the same logarithmic taper, so its
    /// normalized wire position is also its horizontal graph position.
    pub fn frequency_x(hz: f64) -> f32 {
        let hz = hz.clamp(Self::MIN_HZ, Self::MAX_HZ);
        ((hz / Self::MIN_HZ).ln() / (Self::MAX_HZ / Self::MIN_HZ).ln()) as f32
    }

    /// Horizontal position of the current cutoff in the canonical response.
    pub fn cutoff_x(&self) -> f32 {
        Self::frequency_x(f64::from(self.cutoff))
    }

    /// Descriptor-backed resonance amount in its normalized `0..1` units.
    /// This is handle state, not a decibel position on the response curve.
    pub fn resonance(&self) -> f32 {
        self.resonance
    }

    pub fn mode(&self) -> &str {
        &self.mode
    }

    pub fn cascade(&self) -> bool {
        self.cascade
    }

    pub fn negative_feedback(&self) -> bool {
        self.negative
    }

    pub fn cutoff_hz(&self) -> f32 {
        self.cutoff
    }

    pub fn drive_db(&self) -> f32 {
        self.drive
    }

    pub fn vowel(&self) -> f32 {
        self.vowel
    }

    /// Small-signal impulse response at 48 kHz with unclamped peak metadata.
    /// Plot +/- 36 dB on the canonical `MIN_HZ..MAX_HZ` log frequency axis at
    /// `RATE`; `samples` are normalized to ±`RANGE_DB` while `peak_db` is not.
    pub fn curve_analysis(&self) -> ResponseCurve {
        let mode = match self.mode.as_str() {
            "low" => Mode::Low,
            "high" => Mode::High,
            "band" => Mode::Band,
            "notch" => Mode::Notch,
            "peak" => Mode::Peak,
            "comb" => Mode::Comb,
            "formant" => Mode::Formant,
            "ladder" => Mode::Ladder,
            _ => {
                return ResponseCurve {
                    samples: vec![0.; Self::POINTS],
                    peak_db: None,
                    peak_x: None,
                    positive_peak_clamped: false,
                };
            }
        };
        let params = FilterParams {
            mode,
            cascade: self.cascade,
            negative_feedback: self.negative,
            cutoff_hz: self.cutoff,
            resonance: self.resonance,
            drive_db: self.drive,
            vowel: self.vowel,
        };
        let mut dsp = Zdf::prepare(Self::RATE);
        let response: Vec<_> = (0..4096)
            .map(|i| f64::from(dsp.process(if i == 0 { 0.001 } else { 0. }, params)) * 1000.)
            .collect();
        let mut peak_db = f64::NEG_INFINITY;
        let mut peak_index = 0;
        let samples = (0..Self::POINTS)
            .map(|i| {
                let hz = Self::MIN_HZ
                    * (Self::MAX_HZ / Self::MIN_HZ).powf(i as f64 / (Self::POINTS - 1) as f64);
                let (s, c) = (std::f64::consts::TAU * hz / f64::from(Self::RATE)).sin_cos();
                let (mut re, mut im) = (0., 0.);
                for &v in &response {
                    (re, im) = (v + re * c - im * s, re * s + im * c);
                }
                let db = 20. * re.hypot(im).max(1e-6).log10();
                if db > peak_db {
                    peak_db = db;
                    peak_index = i;
                }
                (db / Self::RANGE_DB).clamp(-1., 1.) as f32
            })
            .collect();
        let peak_db = peak_db.is_finite().then_some(peak_db as f32);
        ResponseCurve {
            samples,
            peak_db,
            peak_x: peak_db.map(|_| peak_index as f32 / (Self::POINTS - 1) as f32),
            positive_peak_clamped: peak_db.is_some_and(|peak| f64::from(peak) > Self::RANGE_DB),
        }
    }

    /// Small-signal impulse response normalized to the visible ±36 dB plot.
    /// Use [`Self::curve_analysis`] when gain peak/clamp feedback is needed.
    pub fn curve(&self) -> Vec<f32> {
        self.curve_analysis().samples
    }
}
