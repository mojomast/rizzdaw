//! Worker-only binding of saved v1 controls to the V8 render node.
//! No preset lookup: a persisted patch carries its actual override values.
//! Unsupported controls must keep the reader on the compatibility print.
use crate::forge_node::{Bank, Patch, control_id};
use rizz_core::NativeInstrumentSlot;
use rizz_dsp::forge::{
    env::Retrigger,
    filter::Mode,
    lfo::{Origin, Rate, Shape},
    matrix::{Route, Source},
    osc::Warp,
    params::RATE_PATTERNS,
    voice,
};
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, Visitor},
};
use serde_json::Value;
use std::collections::BTreeMap;

/// Worker-owned catalog for one project load, compile or save. Only registered
/// names enter the cache. The immutable mip levels can outlive this resolver
/// in any number of print jobs or concurrently active plans.
#[derive(Default)]
pub struct RecipeBanks(BTreeMap<&'static str, Bank>);

impl RecipeBanks {
    /// Resolve an exact durable ID. Never substitute Basic for a missing ID.
    pub fn resolve(&mut self, name: &str) -> Option<Bank> {
        if let Some(bank) = self.0.get(name) {
            return Some(bank.clone());
        }
        let recipe = rizz_dsp::forge::recipes::find(name)?;
        let bank = Bank::build(&recipe.frames())?;
        self.0.insert(recipe.name, bank.clone());
        Some(bank)
    }

    /// Compile the saved controls against exactly the same table resolver as
    /// compatibility print publication and verification.
    pub fn bind(&mut self, raw: &str) -> Result<Patch, String> {
        bind(raw, |name| self.resolve(name))
    }
}

/// Return the exact oscillator table names referenced by a patch, including
/// the implicit `Basic` default for omitted fields, without generating any
/// recipe frames. Full control validation still belongs to `bind`; this helper
/// exists so session envelopes can validate portable recipe identity before
/// preparing or publishing a replacement.
pub fn table_references(raw: &str) -> Result<[String; 2], String> {
    if raw.len() > NativeInstrumentSlot::MAX_PATCH_BYTES {
        return Err("patch: exceeds 128 KiB".into());
    }
    let saved = read_patch(raw)?;
    let table = |key: &str| {
        saved
            .set
            .get(key)
            .map_or(Some("Basic"), Value::as_str)
            .filter(|s| token(s))
            .map(str::to_owned)
            .ok_or_else(|| format!("set.{key}: unknown table"))
    };
    Ok([table("osc1.table")?, table("osc2.table")?])
}

// Decode typed objects directly from the raw string: Value would discard
// repeated keys (including equivalent JSON escapes) before validation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    #[serde(default, deserialize_with = "present")]
    preset: Option<String>,
    #[serde(deserialize_with = "controls")]
    set: BTreeMap<String, Value>,
    #[serde(default)]
    route: Vec<Assignment>,
}

pub(crate) const EMPTY_PRESET: &str = "Unknown Forge preset has no embedded settings";

pub(crate) fn unresolved_preset(name: Option<&str>, empty: bool) -> bool {
    empty && name.is_some_and(|id| rizz_dsp::forge::presets::find(id).is_none())
}

// Keep label-independent patches and the anonymous v1 default playable.
// Check this before a portable envelope can apply its host overrides or a
// worker can resolve a missing named sound to two implicit Basic tables.
fn read_patch(raw: &str) -> Result<Saved, String> {
    let saved: Saved = serde_json::from_str(raw).map_err(|e| format!("patch: {e}"))?;
    if saved.version != 1 {
        return Err("version: unsupported".into());
    }
    let id = saved.preset.as_deref();
    if id.is_some_and(|id| !token(id)) {
        return Err("preset: invalid ID".into());
    }
    if unresolved_preset(id, saved.set.is_empty()) {
        return Err(EMPTY_PRESET.into());
    }
    Ok(saved)
}

#[test]
fn unresolved_or_invalid_names_reject_before_exact_portable_encoding() {
    use crate::forge_live::{
        PARAM_COUNT, RecipeStateClass, decode_session_state, encode_session_state,
    };
    let missing = r#"{"version":1,"preset":"Missing Reed","set":{}}"#;
    assert_eq!(table_references(missing).unwrap_err(), EMPTY_PRESET);
    let mut resolved = false;
    let outcome = bind(missing, |_| {
        resolved = true;
        None
    });
    assert_eq!(outcome.err().as_deref(), Some(EMPTY_PRESET));
    assert!(!resolved);
    assert!(encode_session_state(missing, [0.5; PARAM_COUNT], RecipeStateClass::Exact).is_err());

    let long = format!(
        r#"{{"version":1,"preset":"{}","set":{{}}}}"#,
        "x".repeat(65)
    );
    for invalid in [
        r#"{"version":1,"preset":"bad\nname","set":{}}"#,
        long.as_str(),
    ] {
        assert_eq!(table_references(invalid).unwrap_err(), "preset: invalid ID");
        assert!(
            encode_session_state(invalid, [0.5; PARAM_COUNT], RecipeStateClass::Exact).is_err()
        );
    }

    let default = r#"{"version":1,"set":{}}"#;
    let embedded = r#"{"version":1,"preset":"Missing Reed","set":{"osc1.pos":0.1}}"#;
    for class in [RecipeStateClass::Exact, RecipeStateClass::Legacy] {
        let valid = encode_session_state(default, [0.5; PARAM_COUNT], class).unwrap();
        assert_eq!(
            decode_session_state(valid.as_bytes()).unwrap().recipe_state,
            class
        );
        let mut envelope: Value = serde_json::from_str(&valid).unwrap();
        assert_eq!(envelope["patch"], default);
        envelope["patch"] = Value::String(missing.to_owned());
        let changed = envelope.to_string();
        assert_ne!(valid, changed);
        assert!(decode_session_state(changed.as_bytes()).is_err());
    }
    for patch in [default, embedded] {
        assert_eq!(table_references(patch).unwrap(), ["Basic", "Basic"]);
        let exact =
            encode_session_state(patch, [0.5; PARAM_COUNT], RecipeStateClass::Exact).unwrap();
        assert_eq!(
            decode_session_state(exact.as_bytes()).unwrap().recipe_state,
            RecipeStateClass::Exact
        );
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    slot: u8,
    source: String,
    #[serde(default, deserialize_with = "present")]
    via: Option<String>,
    dest: String,
    depth: f64,
}

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

// Map-only decoding also excludes positional arrays accepted by serde structs.
struct Object<T>(T);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Map<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Map<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a pattern object")
            }
            fn visit_map<A: MapAccess<'de>>(self, a: A) -> Result<Self::Value, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(a)).map(Object)
            }
        }
        d.deserialize_map(Map(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    #[serde(default, deserialize_with = "present")]
    mode: Option<String>,
    steps: Vec<Object<Step>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    length: String,
    rate: String,
}

fn controls<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Value>, D::Error> {
    struct Controls;
    impl<'de> Visitor<'de> for Controls {
        type Value = BTreeMap<String, Value>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a set of Forge parameters")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some(key) = input.next_key::<String>()? {
                if out.contains_key(&key) {
                    return Err(A::Error::custom(format!("set.{key}: duplicate parameter")));
                }
                if out.len() >= 512 {
                    return Err(A::Error::custom("set: more than 512 controls"));
                }
                if RATE_PATTERNS.contains(&key.as_str()) {
                    let Object(pattern) = input.next_value::<Object<Pattern>>()?;
                    let steps: Vec<_> = pattern
                        .steps
                        .into_iter()
                        .map(|Object(s)| serde_json::json!({"length":s.length,"rate":s.rate}))
                        .collect();
                    out.insert(key,serde_json::json!({"mode":pattern.mode.as_deref().unwrap_or("reset"),"steps":steps}));
                    continue;
                }
                let value: Value = input.next_value()?;
                if matches!(value, Value::Object(_) | Value::Array(_) | Value::Null) {
                    return Err(A::Error::custom(format!(
                        "set.{key}: unsupported structural control"
                    )));
                }
                out.insert(key, value);
            }
            Ok(out)
        }
    }
    d.deserialize_map(Controls)
}

fn ordinal(text: &str, max: usize) -> Option<usize> {
    let n = text.parse::<usize>().ok()?;
    if n == 0 || n > max || n.to_string() != text {
        return None;
    }
    Some(n - 1)
}

fn source(text: &str) -> Option<Source> {
    let number = |prefix, max| ordinal(text.strip_prefix(prefix)?, max).map(|n| n as u8 + 1);
    Some(match text {
        "velocity" => Source::Velocity,
        "key" => Source::Key,
        "wheel" => Source::Wheel,
        "random" => Source::Random,
        "pressure" => Source::Pressure,
        "bend" => Source::Bend,
        "constant" => Source::Constant,
        _ => {
            return number("env", 3)
                .map(Source::Env)
                .or_else(|| number("lfo", 4).map(Source::Lfo))
                .or_else(|| number("macro", 8).map(Source::Macro));
        }
    })
}

fn token(text: &str) -> bool {
    (1..=64).contains(&text.chars().count()) && !text.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
}

fn normalized(v: &Value) -> Option<f64> {
    v.as_f64().filter(|v| (0.0..=1.).contains(v))
}

fn choice(v: &Value, min: u8, max: u8) -> Option<u8> {
    u8::try_from(v.as_u64()?)
        .ok()
        .filter(|n| (min..=max).contains(n))
}

/// Compile the voice settings and routes of an expanded patch. Table names
/// are resolved from the caller's immutable bank on this worker only.
///
/// # Errors
/// Reject unknown or inactive controls rather than auditioning different audio.
pub fn bind(raw: &str, mut bank: impl FnMut(&str) -> Option<Bank>) -> Result<Patch, String> {
    if raw.len() > NativeInstrumentSlot::MAX_PATCH_BYTES {
        return Err("patch: exceeds 128 KiB".into());
    }
    let saved = read_patch(raw)?;
    if saved.route.len() > 16 {
        return Err("route: more than 16 slots".into());
    }
    let mut table = |key: &str| {
        let name = saved.set.get(key).map_or(Some("Basic"), Value::as_str);
        name.filter(|s| token(s))
            .and_then(&mut bank)
            .ok_or_else(|| format!("set.{key}: unknown table"))
    };
    let mut p = Patch::defaults([table("osc1.table")?, table("osc2.table")?]);
    for (i, item) in saved.route.iter().enumerate() {
        let path = |key| format!("route[{i}].{key}");
        if !(1..=16).contains(&item.slot) {
            return Err(path("slot"));
        }
        let slot = &mut p.routes[usize::from(item.slot - 1)];
        if slot.is_some() {
            return Err(format!("{}: duplicate", path("slot")));
        }
        if !(-1.0..=1.).contains(&item.depth) {
            return Err(path("depth"));
        }
        *slot = Some(Route {
            source: source(&item.source).ok_or_else(|| path("source"))?,
            via: item
                .via
                .as_deref()
                .map(|s| source(s).ok_or_else(|| path("via")))
                .transpose()?,
            dest: control_id(&item.dest).ok_or_else(|| path("dest"))?,
            depth: item.depth as f32,
        });
    }
    for (key, value) in &saved.set {
        if let Some(i) = RATE_PATTERNS.iter().position(|&k| k == key) {
            p.patterns[i] = Some(Box::new(crate::modulators::rate_pattern(
                value,
                &format!("set.{key}"),
            )?));
            continue;
        }
        apply(&mut p, key, value)
            .ok_or_else(|| format!("set.{key}: unsupported parameter or value"))?;
    }
    for (i, lfo) in p.lfos.iter_mut().enumerate() {
        let name = format!("lfo{}", i + 1);
        if let Rate::FreeHz(hz) = &mut lfo.rate {
            if p.patterns[i].is_some() {
                return Err(format!("set.{name}.pattern: requires synced rate"));
            }
            if let Some(rate) = saved.set.get(&format!("{name}.rate")) {
                *hz = 0.01
                    * 4000f64.powf(normalized(rate).ok_or_else(|| format!("set.{name}.rate"))?);
            }
        } else if matches!(lfo.origin, Origin::Free) {
            return Err(format!("set.{name}.origin: free origin requires free Hz"));
        }
        if p.global[i] && !matches!(lfo.origin, Origin::Transport) {
            return Err(format!("set.{name}.global: requires transport origin"));
        }
    }
    Ok(p)
}

fn apply(p: &mut Patch, key: &str, v: &Value) -> Option<()> {
    let x = || normalized(v).map(|n| n as f32);
    let toggle = |off, on| match v.as_str()? {
        s if s == off => Some(false),
        s if s == on => Some(true),
        _ => None,
    };
    let pieces: Vec<_> = key.split('.').collect();
    let channel = |prefix, max| ordinal(pieces[0].strip_prefix(prefix)?, max);
    match pieces.as_slice() {
        ["mode"] => {
            p.voices.mode = match v.as_str()? {
                "poly" => voice::Mode::Poly,
                "mono" => voice::Mode::Mono,
                "legato" => voice::Mode::Legato,
                _ => return None,
            }
        }
        ["polyphony"] => p.voices.polyphony = choice(v, 1, 32)?,
        ["routing"] => p.parallel = toggle("serial", "parallel")?,
        ["glide", "time"] => p.voices.glide_s = x()? * 2.,
        ["glide", "trigger"] => p.voices.legato_only = toggle("always", "legato")?,
        ["glide", "type"] => p.voices.constant_rate = toggle("time", "rate")?,
        ["matrix", n, "depth"] => {
            p.routes[ordinal(n, 16)?].as_mut()?.depth = (2. * normalized(v)? - 1.) as f32
        }
        [_] => p.macros[channel("macro", 8)?] = x()?,
        [_, fields @ ..] if pieces[0].starts_with("osc") => {
            let i = channel("osc", 2)?;
            let osc = &mut p.oscillators[i];
            match fields {
                ["table"] => (), // Resolved by bind.
                ["pos"] => osc.pos = x()?,
                ["level"] => p.levels[i] = x()?,
                ["warp", "amount"] => osc.amount = x()?,
                ["warp", "mode"] => {
                    osc.warp = match v.as_str()? {
                        "none" => Warp::None,
                        "bend" => Warp::Bend,
                        "sync" => Warp::Sync,
                        "mirror" => Warp::Mirror,
                        "pulse-width" => Warp::PulseWidth,
                        "sync-aa" => Warp::SyncAa,
                        "mirror-aa" => Warp::MirrorAa,
                        _ => return None,
                    }
                }
                ["unison"] => osc.unison = choice(v, 1, 16)?,
                ["detune"] => osc.detune_cents = 100. * x()?,
                ["curve"] => osc.curve = (0.25 * 16f64.powf(normalized(v)?)) as f32,
                ["spread"] => osc.spread = x()?,
                ["blend"] => osc.blend = x()?,
                ["random"] => osc.random = x()?,
                _ => return None,
            }
        }
        [_, field] if pieces[0].starts_with("filter") => {
            let i = channel("filter", 2)?;
            let filter = &mut p.filters[i];
            match *field {
                "cutoff" => filter.cutoff_hz = (20. * 1000f64.powf(normalized(v)?)) as f32,
                "resonance" => filter.resonance = x()?,
                "drive" => filter.drive_db = x()? * 36.,
                "vowel" => filter.vowel = x()?,
                "cascade" => filter.cascade = v.as_bool()?,
                "negative" => filter.negative_feedback = v.as_bool()?,
                "mode" => {
                    p.filter_enabled[i] = v != "off";
                    filter.mode = match v.as_str()? {
                        "low" | "off" => Mode::Low,
                        "band" => Mode::Band,
                        "high" => Mode::High,
                        "notch" => Mode::Notch,
                        "peak" => Mode::Peak,
                        "ladder" => Mode::Ladder,
                        "comb" => Mode::Comb,
                        "formant" => Mode::Formant,
                        _ => return None,
                    };
                }
                _ => return None,
            }
        }
        [_, field] if pieces[0].starts_with("env") => {
            let i = channel("env", 3)?;
            let env = &mut p.envelopes[i];
            let seconds = || normalized(v).map(|n| (0.001 * 20000f64.powf(n)) as f32);
            match *field {
                "attack" => env.attack_s = x()? * 10.,
                "decay" => env.decay_s = seconds()?,
                "sustain" => env.sustain = x()?,
                "release" => env.release_s = seconds()?,
                "attack_curve" => env.curves[0] = 200. * x()? - 100.,
                "decay_curve" => env.curves[1] = 200. * x()? - 100.,
                "release_curve" => env.curves[2] = 200. * x()? - 100.,
                "retrigger" => {
                    p.retrigger[i] = match v.as_str()? {
                        "restart" => Retrigger::Restart,
                        "legato" => Retrigger::Legato,
                        "reset-to-zero" => Retrigger::ResetToZero,
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        [_, fields @ ..] => {
            let i = channel("lfo", 4)?;
            let lfo = &mut p.lfos[i];
            match fields {
                ["sync"] if v == "free" => lfo.rate = Rate::FreeHz(1.),
                ["sync"] => lfo.rate = Rate::Sync(crate::modulators::division(v.as_str()?)?),
                ["rate"] => {
                    normalized(v)?;
                }
                ["fine"] => lfo.fine = 0.5 * 4f64.powf(normalized(v)?),
                ["phase"] => lfo.phase_deg = normalized(v)? * 360.,
                ["delay"] => lfo.delay_bars = normalized(v)? * 4.,
                ["fade"] => lfo.fade_bars = normalized(v)? * 4.,
                ["width"] => lfo.width = (0.01 + 0.98 * normalized(v)?) as f32,
                ["bipolar"] => lfo.bipolar = v.as_bool()?,
                ["global"] => p.global[i] = v.as_bool()?,
                ["count"] => lfo.count = choice(v, 2, 32)?,
                ["step", n, "value"] => lfo.steps[ordinal(n, 32)?].0 = 2. * x()? - 1.,
                ["step", n, "glide"] => lfo.steps[ordinal(n, 32)?].1 = x()?,
                ["origin"] => {
                    lfo.origin = match v.as_str()? {
                        "transport" => Origin::Transport,
                        "note" => Origin::Note,
                        "free" => Origin::Free,
                        _ => return None,
                    }
                }
                ["shape"] => {
                    lfo.shape = match v.as_str()? {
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
                    }
                }
                _ => return None,
            }
        }
        [] => return None,
    }
    Some(())
}
