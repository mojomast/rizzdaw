//! CR-013 track modulation. Decode on the original track, prune follower
//! dependencies before scheduling, then compile with the final PDC layout.
//!
//! Host sequence: resolve on original owners, then [`Resolved::expand`] on
//! actual strips. Union all candidate edges with validated audio dependencies
//! for [`cycles`], prune, then rebuild order, solo dependencies and PDC. Use
//! only surviving taps. Delay the earlier path externally; a key's latency in
//! [`Resolved::compile`] is identity metadata, not an audio delay line.
//! Feed [`Plan::push`] once per aligned frame. Use real delayed transport
//! stamps for [`Plan::write`] across wraps. Feed private blocks fresh Flow or
//! manual bases; pass Forge its offset unfinalized. Preserve history on wraps.
//! Prepare exact seeks by replaying *all* state from origin off callback;
//! revision-check at install, skip transfer and retire displaced storage off RT.
use rizz_core::{
    ConstantTempoMap, DeviceId, DeviceKind, Passthrough, TempoBpm, Ticks, TimeMap, Track, TrackId,
    params::ParamDesc,
};
use rizz_dsp::motion::{
    division::Division,
    lfo::Shape,
    rate_pattern::{MAX_STEPS, PatternMode, PatternStep, RatePattern, StepRate},
    steps::Step,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod inserts;

pub const KEY: &str = "org.rizzdaw.modulators";
pub const MAX_BYTES: usize = 131072;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Address {
    Device(DeviceId, String),
    Macro(u8),
    Forge(String),
}
struct Target {
    address: Address,
    depth: f32,
    bipolar: bool,
}
#[derive(PartialEq)]
enum Source {
    Lfo(
        Division,
        Wave,
        f64,
        Option<Box<RatePattern>>,
        Option<std::ops::Range<i64>>,
    ),
    Steps(Division, Vec<Step>, f32),
    Random(Division, bool),
    Follower(TrackId, f32, f32, f32, Option<f32>),
}
#[derive(PartialEq)]
struct Wave(&'static str);
const WAVES: [(&str, Shape); 7] = [
    ("sine", Shape::Sine),
    ("triangle", Shape::Triangle),
    ("saw_up", Shape::SawUp),
    ("saw_down", Shape::SawDown),
    ("square", Shape::Square),
    ("sample_hold", Shape::Hold),
    ("smooth_random", Shape::SmoothRandom),
];
struct Slot {
    index: u8,
    source: Source,
    targets: Vec<Target>,
}
pub struct Extension(Vec<Slot>);

fn fields(v: &Value, path: &str, allowed: &[&str]) -> Result<(), String> {
    for k in v
        .as_object()
        .ok_or_else(|| format!("{path}: expected object"))?
        .keys()
    {
        if !allowed.contains(&k.as_str()) {
            return Err(format!("{path}.{k}: unknown field"));
        }
    }
    Ok(())
}
fn number(v: &Value, p: &str, k: &str, min: f64, max: f64) -> Result<f64, String> {
    v[k].as_f64()
        .filter(|x| (min..=max).contains(x) && (*x == 0. || *x as f32 != 0.))
        .ok_or_else(|| format!("{p}.{k}: expected {min}..{max}"))
}
fn list<'a>(v: &'a Value, p: &str, k: &str, min: usize, max: usize) -> Result<&'a [Value], String> {
    v[k].as_array()
        .filter(|a| (min..=max).contains(&a.len()))
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{p}.{k}: expected {min}..{max} entries"))
}
fn id<T: std::str::FromStr + ToString>(v: &Value, p: &str, k: &str) -> Result<T, String> {
    v[k].as_str()
        .and_then(|s| s.parse::<T>().ok().filter(|x| x.to_string() == s))
        .ok_or_else(|| format!("{p}.{k}: expected lowercase UUID"))
}
pub(crate) fn division(s: &str) -> Option<Division> {
    s.parse().ok()
}
/// Compile one structural rate pattern off the audio thread. Shared by the
/// track LFO and the instrument patch editor. Paths point into the caller's wire object.
///
/// # Errors
/// Unknown fields, unsupported divisions, or an invalid step count.
pub fn rate_pattern(v: &Value, path: &str) -> Result<RatePattern, String> {
    fields(v, path, &["mode", "steps"])?;
    let mode = match v.get("mode") {
        None => PatternMode::Reset,
        Some(s) if s == "reset" => PatternMode::Reset,
        Some(s) if s == "continuous" => PatternMode::Continuous,
        _ => return Err(format!("{path}.mode: expected reset or continuous")),
    };
    let steps = list(v, path, "steps", 1, MAX_STEPS)?;
    let mut compiled = Vec::with_capacity(steps.len());
    for (i, step) in steps.iter().enumerate() {
        let p = format!("{path}.steps[{i}]");
        fields(step, &p, &["length", "rate"])?;
        let read = |key: &str| {
            step[key]
                .as_str()
                .and_then(division)
                .ok_or_else(|| format!("{p}.{key}: invalid division"))
        };
        let length = read("length")?;
        let rate = if step["rate"] == "hold" {
            StepRate::Hold
        } else {
            StepRate::Sync(read("rate")?)
        };
        compiled.push(PatternStep::new(length, rate));
    }
    RatePattern::compile(mode, &compiled).map_err(|e| format!("{path}.steps: {e:?}"))
}

fn source(v: &Value, p: &str) -> Result<Source, String> {
    let sync = || {
        v["sync"]
            .as_str()
            .and_then(division)
            .ok_or_else(|| format!("{p}.sync: invalid division"))
    };
    let n = |k, a, b| number(v, p, k, a, b).map(|x| x as f32);
    Ok(match v["type"].as_str() {
        Some("steps") => {
            fields(v, p, &["type", "sync", "steps", "swing"])?;
            let mut table = Vec::new();
            for (i, s) in list(v, p, "steps", 2, 64)?.iter().enumerate() {
                let q = format!("{p}.steps[{i}]");
                fields(s, &q, &["value", "glide", "probability"])?;
                table.push(Step {
                    value: number(s, &q, "value", -1., 1.)? as f32,
                    glide: number(s, &q, "glide", 0., 1.)? as f32,
                    probability: number(s, &q, "probability", 0., 1.)? as f32,
                });
            }
            Source::Steps(sync()?, table, n("swing", 0., 0.6)?)
        }
        Some("random") => {
            fields(v, p, &["type", "sync", "mode"])?;
            Source::Random(
                sync()?,
                match v["mode"].as_str() {
                    Some("stepped") => false,
                    Some("smooth") => true,
                    _ => return Err(format!("{p}.mode")),
                },
            )
        }
        Some("follower") => {
            fields(
                v,
                p,
                &[
                    "type",
                    "from",
                    "attack_ms",
                    "release_ms",
                    "gain_db",
                    "focus_hz",
                ],
            )?;
            Source::Follower(
                id(v, p, "from")?,
                n("attack_ms", 0.1, 500.)?,
                n("release_ms", 1., 2000.)?,
                n("gain_db", -24., 24.)?,
                v.get("focus_hz")
                    .map(|_| n("focus_hz", 20., 20000.))
                    .transpose()?,
            )
        }
        Some("lfo") => {
            fields(
                v,
                p,
                &[
                    "type",
                    "sync",
                    "retrigger",
                    "shape",
                    "phase_deg",
                    "pattern",
                    "depth_window",
                ],
            )?;
            if v["retrigger"] != "transport" {
                return Err(format!("{p}.retrigger"));
            }
            let (wave, _) = WAVES
                .into_iter()
                .find(|(s, _)| v["shape"] == *s)
                .ok_or_else(|| format!("{p}.shape"))?;
            let window = if let Some(w) = v.get("depth_window") {
                let name = format!("{p}.depth_window");
                fields(w, &name, &["start_tick", "end_tick"])?;
                let tick = |k: &str| {
                    w[k].as_i64()
                        .filter(|n| (0..=1_000_000_000).contains(n))
                        .ok_or_else(|| format!("{name}.{k}: expected a nonnegative project tick"))
                };
                let span = tick("start_tick")?..tick("end_tick")?;
                if span.is_empty() {
                    return Err(format!("{name}.end_tick: expected a tick after start_tick"));
                }
                Some(span)
            } else {
                None
            };
            Source::Lfo(
                sync()?,
                Wave(wave),
                v.get("phase_deg")
                    .map(|_| number(v, p, "phase_deg", 0., 360.))
                    .transpose()?
                    .unwrap_or(0.),
                v.get("pattern")
                    .map(|pattern| rate_pattern(pattern, &format!("{p}.pattern")).map(Box::new))
                    .transpose()?,
                window,
            )
        }
        _ => return Err(format!("{p}.type")),
    })
}
fn segment(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}
fn address(v: &Value, p: &str) -> Result<Address, String> {
    let err = || format!("{p}.param: invalid address");
    let k = v["param"]
        .as_str()
        .filter(|s| s.len() <= 128)
        .ok_or_else(err)?;
    if v.get("device").is_some() {
        if !segment(k) {
            return Err(err());
        }
        return Ok(Address::Device(id(v, p, "device")?, k.into()));
    }
    if let Some([n @ b'1'..=b'8']) = k.strip_prefix("rack.macro.").map(str::as_bytes) {
        return Ok(Address::Macro(n - b'0'));
    }
    if k.strip_prefix("forge.")
        .is_some_and(|s| s.split('.').all(segment))
    {
        return Ok(Address::Forge(k.into()));
    }
    Err(err())
}

fn check_size(v: &Value) -> Result<(), String> {
    if v.to_string().len() > MAX_BYTES {
        return Err(format!("{KEY}: too large"));
    }
    Ok(())
}
/// A failure makes the whole extension opaque. Never serialize a resolved plan.
pub fn decode(v: &Value) -> Result<Extension, String> {
    check_size(v)?;
    fields(v, KEY, &["version", "modulators"])?;
    number(v, KEY, "version", 1., 1.)?;
    let mut slots = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, m) in list(v, KEY, "modulators", 0, 8)?.iter().enumerate() {
        let p = format!("modulators[{i}]");
        fields(m, &p, &["slot", "source", "targets"])?;
        let index = number(m, &p, "slot", 0., 7.)?;
        if index.fract() != 0. || !seen.insert(index as u8) {
            return Err(format!("{p}.slot: expected distinct integer"));
        }
        let source = source(&m["source"], &format!("{p}.source"))?;
        let mut targets: Vec<Target> = Vec::new();
        for (j, t) in list(m, &p, "targets", 0, 8)?.iter().enumerate() {
            let q = format!("{p}.targets[{j}]");
            fields(t, &q, &["device", "param", "depth", "polarity"])?;
            let address = address(t, &q)?;
            if targets.iter().any(|a| a.address == address) {
                return Err(format!("{q}.param: duplicate"));
            }
            let bipolar = match t["polarity"].as_str() {
                Some("bipolar") => true,
                Some("unipolar") => false,
                _ => return Err(format!("{q}.polarity")),
            };
            targets.push(Target {
                address,
                bipolar,
                depth: number(t, &q, "depth", -1., 1.)? as f32,
            });
        }
        slots.push(Slot {
            index: index as u8,
            source,
            targets,
        });
    }
    Ok(Extension(slots))
}
fn data(track: &Track) -> Result<serde_json::Map<String, Value>, String> {
    serde_json::from_str(track.passthrough().as_json().unwrap_or("{}"))
        .map_err(|_| format!("{KEY}: invalid track data"))
}
pub fn read(track: &Track) -> Result<Option<Extension>, String> {
    data(track)?.get(KEY).map(decode).transpose()
}

pub type SourceId = (TrackId, u8);

/// A surviving track modulation route, identified by owner and zero-based slot.
/// Polarity is the **destination** interpretation, after any source conversion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsertRoute {
    pub source: SourceId,
    /// Signed fraction of the descriptor's normalized travel, -1 through +1.
    pub depth: f32,
    pub bipolar: bool,
}

/// One plan's bounded observation of a directly modulated built-in parameter.
/// Read on the control thread. Match generation, device and descriptor key.
/// The most recent nonnegative span end may be from prepared replay, before
/// installation, or before a stop or same-plan seek. This does not establish
/// transport position or audible playback. Discard cached views on transitions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsertReading<'a> {
    pub generation: u64,
    pub device: DeviceId,
    pub desc: &'static ParamDesc,
    pub base_plain: f32,
    /// Last target supplied to the processor, before its internal smoothing.
    /// Absent without an observed write at matching base bits. An A→B→A
    /// knob edit between spans can expose A's last observation again.
    pub target_plain: Option<f32>,
    /// Possible low, base, high. Not the extrema of the last block.
    pub normalized_span: [f32; 3],
    /// Up to eight compiled routes, ordered by slot. A windowed route is
    /// included even when the last sample was outside its active interval.
    pub routes: &'a [InsertRoute],
}

/// Owner and slot, key, expanded consumer (one tuple per dependent strip).
pub type Dependency = (SourceId, TrackId, TrackId);

/// Iterative Kosaraju on the union. Test all edges before removing any;
/// one internal edge disables the entire slot, not just one macro consumer.
pub fn cycles(audio: &[(TrackId, TrackId)], followers: &[Dependency]) -> BTreeSet<SourceId> {
    let mut forward = BTreeMap::<_, Vec<_>>::new();
    let mut reverse = BTreeMap::<_, Vec<_>>::new();
    for (a, b) in audio
        .iter()
        .copied()
        .chain(followers.iter().map(|&(_, a, b)| (a, b)))
    {
        forward.entry(a).or_default().push(b);
        reverse.entry(b).or_default().push(a);
    }
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    for &root in forward.keys() {
        let mut stack = vec![(root, false)];
        while let Some((node, exit)) = stack.pop() {
            if exit {
                order.push(node)
            } else if seen.insert(node) {
                stack.push((node, true));
                stack.extend(
                    forward
                        .get(&node)
                        .into_iter()
                        .flatten()
                        .map(|&n| (n, false)),
                );
            }
        }
    }
    let mut component = BTreeMap::new();
    for root in order.into_iter().rev() {
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if let std::collections::btree_map::Entry::Vacant(e) = component.entry(n) {
                e.insert(root);
                stack.extend(reverse.get(&n).into_iter().flatten().copied());
            }
        }
    }
    followers
        .iter()
        .filter_map(|&(id, a, b)| (id.0 == a || component[&a] == component[&b]).then_some(id))
        .collect()
}

use rizz_dsp::forge::params::{ParamId, Registry, Taper};

/// Only the enabled global Forge instance on `track` may supply this registry.
/// `keys` names unique original post-fader taps; muted taps remain available.
pub struct Owner<'a> {
    pub track: &'a Track,
    pub keys: &'a BTreeSet<TrackId>,
    pub forge: Option<&'a dyn Registry>,
}

#[derive(Clone, Copy)]
pub enum Destination {
    Device {
        device: DeviceId,
        index: usize,
        desc: &'static ParamDesc,
    },
    Macro {
        index: usize,
        manual: f32,
    },
    Forge {
        id: ParamId,
        min: f32,
        max: f32,
        default: f32,
    },
}
fn destination(
    owner: &Owner<'_>,
    rack: Option<&crate::music_rack::MusicRack>,
    addr: &Address,
) -> Option<Destination> {
    Some(match addr {
        Address::Device(device, key) => {
            let mut devices = owner.track.devices().iter().filter(|d| d.id() == *device);
            let d = devices.next()?;
            if devices.next().is_some() || !d.enabled() || key == "bpm" {
                return None;
            }
            let DeviceKind::Builtin(kind) = d.kind() else {
                return None;
            };
            let mut params = rizz_dsp::builtin_params(*kind)
                .iter()
                .enumerate()
                .filter(|(_, p)| p.key == key);
            let (index, desc) = params.next()?;
            if params.next().is_some() || desc.is_discrete() || desc.check().is_err() {
                return None;
            }
            Destination::Device {
                device: *device,
                index,
                desc,
            }
        }
        Address::Macro(n) => {
            let index = usize::from(*n) - 1;
            Destination::Macro {
                index,
                manual: rack?.macros[index],
            }
        }
        Address::Forge(key) => {
            let reg = owner.forge?;
            let id = reg.resolve(key)?;
            let ds = reg.descriptors();
            let d = ds.get(usize::from(id.0))?;
            if d.key != key
                || ds.iter().filter(|p| p.key == key).count() != 1
                || !matches!(d.taper, Taper::Linear | Taper::Log)
                || !d.min.is_finite()
                || !d.max.is_finite()
                || d.min >= d.max
                || !(d.min..=d.max).contains(&d.default)
                || matches!(d.taper, Taper::Log) && d.min <= 0.
            {
                return None;
            }
            Destination::Forge {
                id,
                min: d.min,
                max: d.max,
                default: d.default,
            }
        }
    })
}
struct Link {
    dest: Destination,
    address: Address,
    depth: f32,
    bipolar: bool,
}
struct Live {
    slot: u8,
    source: Source,
    links: Vec<Link>,
}
pub struct Resolved {
    owner: TrackId,
    live: Vec<Live>,
}
impl Owner<'_> {
    /// Missing and opaque payloads both select the legacy signal path.
    pub fn resolve(&self) -> Resolved {
        let ext = read(self.track).ok().flatten().unwrap_or(Extension(vec![]));
        self.bind(ext, None).unwrap_or_else(|_| Resolved {
            owner: self.track.id(),
            live: vec![],
        })
    }
    fn bind(&self, ext: Extension, edit: Option<&Extension>) -> Result<Resolved, String> {
        let owner = self.track.id();
        let mut live = vec![];
        let rack = crate::music_rack::MusicRack::read(self.track)
            .ok()
            .flatten()
            .filter(|r| !r.bypass && r.check_track(self.track).is_ok());
        for (
            i,
            Slot {
                index,
                source,
                targets,
            },
        ) in ext.0.into_iter().enumerate()
        {
            let prior = edit.and_then(|old| old.0.iter().find(|s| s.index == index));
            let mut available = true;
            if let Source::Follower(from, ..) = source {
                available = self.keys.contains(&from);
                if edit.is_some()
                    && (from == owner
                        || !available
                            && !prior.is_some_and(
                                |s| matches!(s.source,Source::Follower(k,..) if k==from),
                            ))
                {
                    return Err(format!("modulators[{i}].source.from: self or missing key"));
                }
            }
            let mut links = vec![];
            for (
                j,
                Target {
                    address,
                    depth,
                    bipolar,
                },
            ) in targets.into_iter().enumerate()
            {
                if let Some(dest) = destination(self, rack.as_ref(), &address) {
                    if available && depth != 0. {
                        links.push(Link {
                            dest,
                            address,
                            depth,
                            bipolar,
                        })
                    }
                } else if edit.is_some()
                    && !prior.is_some_and(|s| s.targets.iter().any(|t| t.address == address))
                {
                    return Err(format!("modulators[{i}].targets[{j}].param: unavailable"));
                }
            }
            if !links.is_empty() {
                live.push(Live {
                    slot: index,
                    source,
                    links,
                })
            }
        }
        live.sort_by_key(|s| s.slot);
        Ok(Resolved { owner, live })
    }
    /// Rebuild candidate edges (including expanded consumers) against the other
    /// tracks. Return a new passthrough only after every check succeeds.
    pub fn edit(
        &self,
        value: Value,
        audio: &[(TrackId, TrackId)],
        others: &[Dependency],
        consumers: impl FnMut(Destination) -> Vec<TrackId>,
    ) -> Result<Passthrough, String> {
        let old = read(self.track)?.unwrap_or(Extension(vec![]));
        let ext = decode(&value)?;
        let order: Vec<_> = ext.0.iter().map(|s| s.index).collect();
        let candidate = self.bind(ext, Some(&old))?;
        let mut edges = candidate.dependencies(consumers);
        edges.extend(others.iter().copied().filter(|e| e.0.0 != self.track.id()));
        for (owner, slot) in cycles(audio, &edges) {
            if owner == self.track.id() {
                let i = order.iter().position(|n| *n == slot).unwrap_or_default();
                return Err(format!("modulators[{i}].source.from: cycle"));
            }
        }
        let mut map = data(self.track)?;
        map.insert(KEY.into(), value);
        Ok(Passthrough::from_json(Value::Object(map).to_string()))
    }
}
impl Resolved {
    /// Resolve each macro to its actual enabled consumers before scheduling.
    /// Empty fanout (e.g. no playable rack layers) disables that assignment
    /// for *all* source types, so an unused control cannot keep a tap alive.
    /// Return the owner strip for ordinary device and Forge destinations.
    pub fn expand(
        &mut self,
        mut consumers: impl FnMut(Destination) -> Vec<TrackId>,
    ) -> Vec<Dependency> {
        let mut edges = BTreeSet::new();
        for s in &mut self.live {
            s.links.retain(|link| {
                let nodes = consumers(link.dest);
                if let Source::Follower(key, ..) = s.source {
                    edges.extend(nodes.iter().map(|&node| ((self.owner, s.slot), key, node)));
                }
                !nodes.is_empty()
            });
        }
        self.live.retain(|s| !s.links.is_empty());
        edges.into_iter().collect()
    }
    /// Non-mutating edge query for validation or after pruning. Use `expand`
    /// first when any destination may have no consumers in the lowered graph.
    pub fn dependencies(
        &self,
        mut consumers: impl FnMut(Destination) -> Vec<TrackId>,
    ) -> Vec<Dependency> {
        let mut edges = BTreeSet::new();
        for s in &self.live {
            if let Source::Follower(key, ..) = s.source {
                for link in &s.links {
                    for node in consumers(link.dest) {
                        edges.insert(((self.owner, s.slot), key, node));
                    }
                }
            }
        }
        edges.into_iter().collect()
    }
    /// Call with the result of `cycles` on the complete graph before computing PDC.
    pub fn prune(&mut self, disabled: &BTreeSet<SourceId>) {
        self.live
            .retain(|s| !disabled.contains(&(self.owner, s.slot)))
    }
    pub fn active(&self) -> usize {
        self.live.iter().map(|s| s.links.len()).sum()
    }
}

use rizz_dsp::{
    forge::Seed,
    motion::{
        follower::Follower,
        lfo::{Clock, Frame, Lfo, LfoParams, Modulator, Origin, Rate},
        random::random,
        steps::{Position, steps as step_value},
    },
    zdf::{Filter, FilterParams, Mode, Zdf},
};

/// Split host/tempo/transport fragments again on the absolute 32-frame grid.
pub fn span(at: i64, remaining: usize) -> usize {
    remaining.min(32 - at.rem_euclid(32) as usize)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Write {
    Plain(f32),
    Forge { base: f32, offset: f64 },
}
impl Destination {
    fn compose(self, base: f32, offset: f64) -> Write {
        let (min, max, default) = match self {
            Self::Device { desc, .. } => (desc.min, desc.max, desc.default),
            Self::Macro { manual, .. } => (0., 1., manual),
            Self::Forge {
                min, max, default, ..
            } => (min, max, default),
        };
        let base = if (min..=max).contains(&base) {
            base
        } else {
            default
        };
        let add = |n: f32| (f64::from(n) + offset).clamp(0., 1.) as f32;
        match self {
            Self::Forge { .. } => Write::Forge { base, offset },
            _ if offset == 0. => Write::Plain(base),
            Self::Macro { .. } => Write::Plain(add(base)),
            Self::Device { desc, .. } => Write::Plain(desc.denormalize(add(desc.normalize(base)))),
        }
    }
}

#[derive(Clone, Copy)]
struct Sample {
    at: i64,
    value: f32,
}
const EMPTY: Sample = Sample { at: -1, value: 0. };
struct State {
    // A7 two-edge step lane. Outside the range the source has no write,
    // including for unipolar destinations (a sample of zero would add 0.5).
    window: Option<std::ops::Range<i64>>,
    // Compiled post-fader source index, departure and upstream path identity.
    input: Option<(usize, usize, blake3::Hash)>,
    slot: u8,
    config: Source,
    seed: u64,
    swing_delay: i64,
    lfo: Option<LfoParams>,
    follower: Option<Detector>,
    tap: Option<(usize, usize)>,
    history: Vec<Sample>,
    cursor: usize,
}
struct Route {
    state: usize,
    bipolar: bool,
    depth: f32,
}
struct Output {
    dest: Destination,
    routes: Vec<Route>,
}
pub struct Plan {
    // Bit zero: clocks; bits 1..8: followers already cached by a rack lane.
    advanced: u16,
    globals: Vec<(usize, usize)>,
    pub(crate) delays: Vec<(DeviceId, crate::rt::StereoDelay)>,
    owner: TrackId,
    rate: u32,
    timeline: Timeline,
    states: Vec<State>,
    outputs: Vec<Output>,
}

/// Bound control history separately from the host's PDC audio delay budget.
pub const MAX_LAG: usize = 65535;
impl Resolved {
    /// `taps` in callback order, paired with their compiled key path latency.
    /// Allocate H = `max_lag` + 1 per active source. For each destination add
    /// its compensated lag to the greatest possible number of subsequent pushes
    /// before its read (e.g. N−1 for an N-frame strip-major batch). Take the
    /// maximum with checked arithmetic; reject overflow or `> MAX_LAG` before
    /// scheduling. At read time pass the actual sum, including batch readback.
    /// Out-of-history and mismatched-stamp reads return `None` (no override).
    pub fn compile(
        self,
        rate: u32,
        bpm: f64,
        max_lag: usize,
        taps: &[(TrackId, usize)],
    ) -> Result<Plan, String> {
        if !(44100..=192000).contains(&rate)
            || max_lag > MAX_LAG
            || taps.len() > 8
            || taps
                .iter()
                .enumerate()
                .any(|(i, (id, _))| taps[..i].iter().any(|(k, _)| k == id))
        {
            return Err("Unsupported modulation clock, tap list or history length".into());
        }
        let mut states = Vec::with_capacity(8);
        let timeline = Timeline::new(rate, bpm)?;
        let mut outputs = BTreeMap::new();
        let owner = self.owner;
        let uuid = owner.as_uuid().as_u128();
        for Live {
            slot,
            source,
            links,
        } in self.live
        {
            let mut tap = None;
            let mut lfo = None;
            let mut window = None;
            match &source {
                Source::Follower(key, ..) => {
                    let Some(i) = taps.iter().position(|(k, _)| k == key) else {
                        continue;
                    };
                    tap = Some((i, taps[i].1))
                }
                Source::Lfo(d, wave, phase, _, ticks) => {
                    if let Some(ticks) = ticks {
                        let frame = |t| timeline.map.ticks_to_samples(Ticks(t)).get();
                        window = Some(frame(ticks.start)..frame(ticks.end));
                    }
                    let (_, shape) = WAVES
                        .into_iter()
                        .find(|(name, _)| wave.0 == *name)
                        .ok_or("Unsupported wave")?;
                    lfo = Some(LfoParams {
                        shape,
                        rate: Rate::Sync(*d),
                        fine: 1.,
                        phase_deg: *phase,
                        origin: if window.is_some() {
                            Origin::Free
                        } else {
                            Origin::Transport
                        },
                        delay_bars: 0.,
                        fade_bars: 0.,
                        bipolar: true,
                        width: 0.5,
                        steps: [(0., 0.); 32],
                        count: 0,
                    });
                }
                _ => {}
            }
            for link in links {
                outputs
                    .entry(link.address)
                    .or_insert_with(|| Output {
                        dest: link.dest,
                        routes: vec![],
                    })
                    .routes
                    .push(Route {
                        state: states.len(),
                        bipolar: link.bipolar,
                        depth: link.depth,
                    });
            }
            let seed = (uuid >> 64) as u64 ^ uuid as u64 ^ u64::from(slot);
            let swing_delay = match &source {
                Source::Steps(d, _, s) => {
                    d.ticks() * (f64::from(*s) * SWING_SCALE as f64).round() as i64
                }
                _ => 0,
            };
            states.push(State {
                window,
                input: None,
                slot,
                seed,
                swing_delay,
                lfo,
                tap,
                follower: source.prepare(rate),
                config: source,
                history: vec![EMPTY; max_lag + 1],
                cursor: 0,
            });
        }
        Ok(Plan {
            advanced: 0,
            globals: Vec::new(),
            delays: Vec::new(),
            owner: self.owner,
            rate,
            timeline,
            states,
            outputs: outputs.into_values().collect(),
        })
    }
}
// Keep the allocating V2 focus stage separate: M1 has no in-place reset,
// and replacing a focused M1 on a transport discontinuity would free buffers.
struct Detector {
    envelope: Follower,
    focus: Option<([Zdf; 2], FilterParams)>,
}
impl Detector {
    fn push(&mut self, mut input: [f32; 2]) -> f32 {
        if let Some((filters, params)) = &mut self.focus {
            for (x, filter) in input.iter_mut().zip(filters) {
                let clean = if x.is_finite() && x.abs() >= 1e-20 {
                    x.clamp(-16., 16.)
                } else {
                    0.
                };
                *x = filter.process(clean, *params);
            }
        }
        self.envelope.push(input)
    }
}
impl Source {
    fn prepare(&self, rate: u32) -> Option<Detector> {
        if let Self::Follower(_, a, r, g, f) = *self {
            let focus = f.map(|hz| {
                (
                    [Zdf::prepare(rate), Zdf::prepare(rate)],
                    FilterParams {
                        mode: Mode::Band,
                        cascade: false,
                        cutoff_hz: hz.min(0.45 * rate as f32),
                        resonance: (1. - std::f32::consts::FRAC_1_SQRT_2) / 0.95,
                        drive_db: 0.,
                        vowel: 0.,
                        negative_feedback: false,
                    },
                )
            });
            Some(Detector {
                envelope: Follower::new(rate, a, r, g, None),
                focus,
            })
        } else {
            None
        }
    }
}
// M1 rounds the swing setting to ten-millionths before multiplying by division.
const SWING_SCALE: i64 = 10_000_000;
struct Timeline {
    map: ConstantTempoMap,
    num: i128,
    den: i128,
}
impl Timeline {
    fn new(rate: u32, bpm: f64) -> Result<Self, String> {
        let map = TempoBpm::new(bpm)
            .and_then(|tempo| ConstantTempoMap::new(tempo, rate))
            .map_err(|e| e.to_string())?;
        // Every legal binary64 tempo is a multiple of 2^-48. Thus the exact
        // frames/tick ratio is (rate * 2^44) / (bpm * 2^48).
        Ok(Self {
            map,
            num: i128::from(rate) << 44,
            den: (bpm * (1_u64 << 48) as f64) as i128,
        })
    }

    fn starts_at(&self, at: i64, whole: i64, frac: i64) -> bool {
        if frac == 0 {
            return self.map.ticks_to_samples(Ticks(whole)).get() == at;
        }
        // Compare the signed residual to half a frame, without first rounding
        // either the fractional tick or its frame to binary64. Subtract before
        // scaling: the two products fit in 126 bits for every i64 clock and
        // supported rate. Overflow after scaling implies a non-nearby frame.
        let scale = i128::from(SWING_SCALE);
        let residual = i128::from(whole) * self.num - i128::from(at) * self.den;
        let Some(delta) = residual
            .checked_mul(scale)
            .and_then(|n| n.checked_add(i128::from(frac) * self.num))
        else {
            return false;
        };
        let half = self.den * (scale / 2);
        delta.unsigned_abs() < half as u128
            || (at > 0 && delta == -half)
            || (at < 0 && delta == half)
    }

    fn position(&self, at: i64, tick: f64, d: Division, delay: i64, seed: u64) -> Position {
        let div = d.ticks();
        let pair = div * 2;
        let start = (tick / pair as f64).floor() as i64 * pair;
        let odd = start + div + delay / SWING_SCALE;
        let mut pos = Position {
            tick,
            division: div as u32,
            seed,
        };
        for (whole, frac) in [(start, 0), (odd, delay % SWING_SCALE), (start + pair, 0)] {
            let candidate = whole as f64 + frac as f64 / SWING_SCALE as f64;
            // At 999 BPM / 44.1 kHz even half a frame spans <0.182 tick.
            // Keep the exact conversion off the ordinary interior-sample path.
            if (candidate - tick).abs() <= 0.5 && self.starts_at(at, whole, frac) {
                pos.tick = candidate;
                break;
            }
        }
        pos
    }
}
impl State {
    fn sample(&mut self, at: i64, tick: f64, time: &Timeline, keys: &[[f32; 2]]) -> Option<f32> {
        if at < 0 {
            return None;
        }
        let pos = |d| time.position(at, tick, d, self.swing_delay, self.seed);
        let x = match &self.config {
            Source::Steps(d, t, s) => step_value(t, *s, pos(*d)),
            Source::Random(d, s) => random(pos(*d), *s),
            Source::Lfo(d, _, _, pattern, ticks) => {
                if self.window.as_ref().is_some_and(|span| !span.contains(&at)) {
                    return None;
                }
                let params = self.lfo.as_ref()?;
                let mut clock = Clock {
                    tick: pos(*d).tick,
                    // V4 also compares half-cycles and phase-shifted edges to
                    // their rounded frames. Continuous waves retain the tick.
                    frame: Some(Frame {
                        absolute: at,
                        sample_rate: time.map.sample_rate(),
                    }),
                    pattern: None,
                    bpm: time.map.tempo().get(),
                    voice_start: ticks.as_ref().map_or(0, |span| span.start),
                    seed: Seed {
                        note_tick: self.seed as i64,
                        key: self.slot,
                    },
                };
                if let Some(pattern) = pattern {
                    clock.pattern = Some(pattern.phase(clock, params));
                }
                Lfo::value(clock, params)
            }
            Source::Follower(..) => self.follower.as_mut()?.push(*keys.get(self.tap?.0)?),
        };
        x.is_finite().then_some(x)
    }
    fn get(&self, lag: usize) -> Option<Sample> {
        let n = self.history.len();
        if lag >= n {
            return None;
        }
        self.history.get((self.cursor + n - lag) % n).copied()
    }
}
impl Plan {
    pub fn active(&self) -> usize {
        self.outputs.iter().map(|o| o.routes.len()).sum()
    }
    /// Bind destination indices once, off RT. One macro may be read at several lags.
    pub fn destinations(&self) -> impl Iterator<Item = Destination> + '_ {
        self.outputs.iter().map(|o| o.dest)
    }
    /// Once per common timeline sample, with post-fader stereo keys aligned to
    /// `now` by PDC. A muted tap supplies zeros; a missing slice supplies no offset.
    pub fn push(&mut self, now: i64, keys: &[[f32; 2]]) {
        let tick =
            now as f64 * self.timeline.map.tempo().get() * 960. / (60. * f64::from(self.rate));
        for state in &mut self.states {
            if state.input.is_some() {
                continue;
            }
            let sample = state
                .sample(now, tick, &self.timeline, keys)
                .map_or(EMPTY, |value| Sample { at: now, value });
            state.cursor = (state.cursor + 1) % state.history.len();
            state.history[state.cursor] = sample;
        }
    }
    /// `at` is Flow's actual delayed transport position, not `now - lag`.
    /// Supply the fresh plain lane/monitor value or unmodified manual parameter.
    pub fn write(&self, index: usize, lag: usize, at: i64, base: f32) -> Option<Write> {
        if at < 0 {
            return None;
        }
        let out = self.outputs.get(index)?;
        let mut offset = 0.;
        let mut live = false;
        for r in &out.routes {
            let s = &self.states[r.state];
            let Some(lag) = lag.checked_sub(s.input.map_or(0, |(_, delay, _)| delay)) else {
                continue;
            };
            let Some(x) = s.get(lag).filter(|x| x.at == at) else {
                continue;
            };
            let v = f64::from(x.value);
            let y = match (s.tap.is_some(), r.bipolar) {
                (true, true) => 2. * v.clamp(0., 1.) - 1.,
                (true, false) => v.clamp(0., 1.),
                (false, true) => v.clamp(-1., 1.),
                (false, false) => (v.clamp(-1., 1.) + 1.) * 0.5,
            };
            live = true;
            offset += y * f64::from(r.depth);
        }
        live.then(|| out.dest.compose(base, offset))
    }
    /// Ordinary swap into a fresh plan with unchanged key routing. Equal key
    /// ID and latency do not prove path identity; if routing can change use
    /// [`Self::transfer_matching`] with host-precomputed continuity decisions.
    pub fn transfer(&mut self, old: &mut Self) {
        self.transfer_matching(old, |_| true);
    }
    /// Return false for each rerouted or uncertain key, even at equal latency.
    /// Use only bounded RT-safe lookups here. Focus buffers stay on their
    /// respective plans for invalidated keys. Matched equal-size rings swap;
    /// resizing copies the shared suffix, so budget swap time accordingly.
    pub fn transfer_matching(&mut self, old: &mut Self, same_path: impl Fn(TrackId) -> bool) {
        if (self.owner, self.rate) != (old.owner, old.rate) {
            return;
        }
        for (id, delay) in &mut self.delays {
            if let Some((_, prev)) = old.delays.iter_mut().find(|(other, _)| other == id) {
                delay.swap_if_same_len(prev);
            }
        }
        for s in &mut self.states {
            if matches!(s.config, Source::Follower(key,..) if !same_path(key)) {
                continue;
            }
            let Some(prev) = old.states.iter_mut().find(|p| {
                s.slot == p.slot
                    && s.config == p.config
                    && s.tap.map(|t| t.1) == p.tap.map(|t| t.1)
                    && s.input.map(|t| t.2) == p.input.map(|t| t.2)
            }) else {
                continue;
            };
            std::mem::swap(&mut s.follower, &mut prev.follower);
            if s.history.len() == prev.history.len() {
                std::mem::swap(&mut s.history, &mut prev.history);
                std::mem::swap(&mut s.cursor, &mut prev.cursor)
            } else {
                s.cursor = s.history.len() - 1;
                for (lag, sample) in s
                    .history
                    .iter_mut()
                    .rev()
                    .take(prev.history.len())
                    .enumerate()
                {
                    *sample = prev.get(lag).unwrap_or(EMPTY)
                }
            }
        }
    }
    /// Invalidate delay and source histories on transport discontinuities.
    pub fn reset(&mut self) {
        for (_, delay) in &mut self.delays {
            delay.reset();
        }
        for s in &mut self.states {
            s.history.fill(EMPTY);
            s.cursor = 0;
            if let (Some(detector), Source::Follower(_, a, r, g, _)) = (&mut s.follower, &s.config)
            {
                detector.envelope = Follower::new(self.rate, *a, *r, *g, None);
                if let Some((filters, _)) = &mut detector.focus {
                    for filter in filters {
                        filter.reset();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{BuiltinKind, DeviceSlot, Rgb};
    use serde_json::json;

    fn filter(id: u128) -> DeviceSlot {
        DeviceSlot::new(
            DeviceId::from_u128(id),
            DeviceKind::Builtin(BuiltinKind::Filter),
        )
    }
    fn track() -> Track {
        Track::new(TrackId::from_u128(1), "test", Rgb::new(0, 0, 0))
            .with_devices(vec![filter(7).into(), filter(8).into()])
    }
    fn target(id: u128) -> Value {
        json!({"device":DeviceId::from_u128(id),"param":"freq_hz","depth":1./3.,"polarity":"bipolar"})
    }
    fn steps() -> Value {
        json!({"type":"steps","sync":"1/8T","swing":0,"steps":[{"value":1,"glide":0,"probability":1},{"value":-1,"glide":0,"probability":1}]})
    }
    fn payload() -> Value {
        json!({"version":1,"modulators":[{"slot":3,"source":steps(),"targets":[target(7),target(8)]}]})
    }
    fn resolve(t: &Track, v: Value, keys: &[TrackId]) -> Resolved {
        let track = t
            .clone()
            .with_passthrough(Passthrough::from_json(json!({(KEY):v}).to_string()));
        Owner {
            track: &track,
            keys: &keys.iter().copied().collect(),
            forge: None,
        }
        .resolve()
    }
    fn plain(w: Option<Write>) -> f32 {
        match w {
            Some(Write::Plain(x)) => x,
            _ => panic!("missing plain write"),
        }
    }
    fn wave_plan(bpm: f64, shape: &str, phase: f64) -> Plan {
        let mut v = payload();
        v["modulators"][0]["source"] = json!({"type":"lfo","shape":shape,"sync":"1/4T","retrigger":"transport","phase_deg":phase});
        resolve(&track(), v, &[])
            .compile(48000, bpm, 34, &[])
            .unwrap()
    }

    #[test]
    fn patterned_lfo_uses_absolute_steps_and_reports_bad_fields() {
        let steps = json!([{"length":"1/4","rate":"1/8T"},{"length":"1/4","rate":"hold"}]);
        let mut v = payload();
        v["modulators"][0]["source"] = json!({"type":"lfo","shape":"square","sync":"1/4","retrigger":"transport","pattern":{"steps":steps}});
        let mut plan = resolve(&track(), v, &[])
            .compile(48000, 140., 8, &[])
            .unwrap();
        crate::alloc_guard::assert_no_alloc(|| {
            // First beat: 3 cycles. Hold the endpoint throughout the second.
            for (at, expected) in [(6856, -1.), (6857, 1.), (32000, 1.), (6856, -1.)] {
                plan.push(at, &[]);
                assert_eq!(plan.states[0].get(0).unwrap().value, expected);
            }
        });
        let path = "source.pattern";
        for (bad, field) in [
            (json!({"mode":null, "steps":steps}), "mode"),
            (json!({"steps":[]}), "steps"),
            (json!({"steps":vec![steps[0].clone();33]}), "steps"),
            (
                json!({"steps":[{"length":"free","rate":"hold"}]}),
                "steps[0].length",
            ),
            (
                json!({"steps":[{"length":"1/4","rate":"1/08"}]}),
                "steps[0].rate",
            ),
            (
                json!({"steps":[{"length":"1/4","rate":"hold","extra":0}]}),
                "steps[0].extra",
            ),
        ] {
            let error = rate_pattern(&bad, path).unwrap_err();
            assert!(error.starts_with(&format!("{path}.{field}:")), "{error}");
        }
    }

    #[test]
    fn depth_window_anchors_step_one_and_releases_both_polarities_at_the_rounded_frame() {
        // 48 kHz / 140 BPM: beat two starts at frame 20571, beat three
        // at 41143. The first step is a quarter; the second would be twice
        // as fast if the pattern were anchored at project origin.
        let mut v = payload();
        let m = &mut v["modulators"][0];
        m["source"] = json!({"type":"lfo","shape":"square","sync":"1/4","retrigger":"transport",
            "depth_window":{"start_tick":960,"end_tick":1920},
            "pattern":{"steps":[{"length":"1/4","rate":"1/4"},{"length":"1/4","rate":"1/8"}]}});
        m["targets"][1]["polarity"] = json!("unipolar");
        let mut plan = resolve(&track(), v.clone(), &[])
            .compile(48000, 140., 8, &[])
            .unwrap();
        crate::alloc_guard::assert_no_alloc(|| {
            for (at, expected) in [
                (20570, None),
                (20571, Some(1.)),
                (30856, Some(1.)),
                (30857, Some(-1.)),
                (41142, Some(-1.)),
                (41143, None),
                (20571, Some(1.)),
            ] {
                plan.push(at, &[]);
                assert_eq!(
                    plan.states[0]
                        .get(0)
                        .filter(|x| x.at == at)
                        .map(|x| x.value),
                    expected
                );
                for i in 0..2 {
                    assert_eq!(plan.write(i, 0, at, 800.).is_some(), expected.is_some());
                }
            }
            assert!(plan.write(0, 2, 41142, 800.).is_some());
            assert!(plan.write(1, 1, 41143, 800.).is_none());
        });
        for invalid in [
            Value::Null,
            json!({}),
            json!({"start_tick":0,"end_tick":0}),
            json!({"start_tick":-1,"end_tick":2}),
            json!({"start_tick":0.5,"end_tick":2}),
            json!({"start_tick":0,"end_tick":1000000001}),
            json!({"start_tick":0,"end_tick":2,"other":0}),
        ] {
            v["modulators"][0]["source"]["depth_window"] = invalid;
            assert!(decode(&v).err().unwrap().contains("depth_window"));
        }
    }

    #[test]
    fn bounded_sine_tracks_first_bar_and_repeats_exactly_on_transport_wrap() {
        let mut v = payload();
        let steps = ["1/4", "1/8", "1/8T", "1/16"].map(|rate| json!({"length":"1/4","rate":rate}));
        v["modulators"][0]["source"] = json!({"type":"lfo","shape":"sine","sync":"1/4","retrigger":"transport","phase_deg":90.,
            "depth_window":{"start_tick":3840,"end_tick":15360},"pattern":{"mode":"reset","steps":steps}});
        for bpm in [140., 150.] {
            let mut plan = resolve(&track(), v.clone(), &[])
                .compile(48000, bpm, 8, &[])
                .unwrap();
            let frames = 48000. * 60. / bpm;
            let edge = |beat: usize| (beat as f64 * frames).round() as i64;
            let mut first = vec![0; (edge(8) - edge(4)) as usize];
            crate::alloc_guard::assert_no_alloc(|| {
                for pass in 0..2 {
                    for at in [edge(4) - 1, edge(16), edge(16) + 1] {
                        plan.push(at, &[]);
                        assert!(plan.write(0, 0, at, 800.).is_none());
                    }
                    for i in 0..4 {
                        for at in edge(4 + i)..edge(5 + i) {
                            plan.push(at, &[]);
                            let x = plan.states[0].get(0).unwrap();
                            assert_eq!(x.at, at);
                            // Sine at +90 degrees; 1, 2, 3, 4 cycles per quarter.
                            let beats = (at as f64 / frames - (4 + i) as f64).max(0.);
                            let expected = (std::f64::consts::TAU * beats * (i + 1) as f64).cos();
                            assert!(
                                (f64::from(x.value) - expected).abs() < 1e-6,
                                "{bpm} {at} {} vs {expected}",
                                x.value
                            );
                            let saved = &mut first[(at - edge(4)) as usize];
                            if pass == 0 {
                                *saved = x.value.to_bits();
                            } else {
                                assert_eq!(*saved, x.value.to_bits());
                            }
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn square_absolute_edges() {
        // At 140 BPM half a cycle takes 6857+1/7 frames. At 150 BPM
        // a one-degree advance moves 6400 to 6364+4/9. Both round down.
        for (bpm, phase, edge) in [(140., 0., 6857), (150., 1., 6364)] {
            let mut p = wave_plan(bpm, "square", phase);
            // Negative control: the former frame-less V4 clock is still high.
            let old = Clock {
                tick: edge as f64 * bpm / 3000.,
                frame: None,
                pattern: None,
                bpm,
                voice_start: 0,
                seed: Seed {
                    note_tick: 0,
                    key: 0,
                },
            };
            assert_eq!(Lfo::value(old, p.states[0].lfo.as_ref().unwrap()), 1.);
            crate::alloc_guard::assert_no_alloc(|| {
                for (at, expected) in [(edge - 1, 2000.), (edge, 20.), (edge + 1, 20.)] {
                    p.push(at, &[]);
                    assert!((plain(p.write(0, 0, at, 200.)) - expected).abs() < 0.02);
                }
            });
        }
        // A continuous wave at this same non-start is *not* snapped to zero.
        let mut p = wave_plan(140., "sine", 0.);
        crate::alloc_guard::assert_no_alloc(|| {
            p.push(6857, &[]);
            let sample = p.states[0].get(0).unwrap().value;
            assert!((sample - 0.00006544985).abs() < 1e-9);
        });
    }

    #[test]
    fn square_partition_seek_and_delayed_wrap() {
        // Push whole grid fragments before reading a strip delayed by 3.
        // Thus the oldest read is 31+3 samples behind the last push.
        for (bpm, edge) in [(140., 6857i64), (150., 6400)] {
            for block in [17, 64, 256, 480, 512, 4096] {
                let mut p = wave_plan(bpm, "square", 0.);
                crate::alloc_guard::assert_no_alloc(|| {
                    let mut at = 0;
                    while at < edge + 5 {
                        let end = (at + block).min(edge + 5);
                        while at < end {
                            let next = at + span(at, (end - at) as usize) as i64;
                            for t in at..next {
                                p.push(t, &[])
                            }
                            for t in at..next {
                                let delayed = t - 3;
                                let w = p.write(1, (next - 1 - delayed) as usize, delayed, 200.);
                                if delayed < 0 {
                                    assert_eq!(w, None)
                                } else {
                                    let expected = if delayed < edge { 2000. } else { 20. };
                                    assert!((plain(w) - expected).abs() < 0.02);
                                }
                            }
                            at = next;
                        }
                    }
                });
                p.reset();
                crate::alloc_guard::assert_no_alloc(|| {
                    p.push(edge, &[]); // direct transport chase to the edge
                    assert_eq!(p.write(1, 1, edge - 1, 200.), None);
                    p.push(0, &[]);
                    assert!((plain(p.write(0, 0, 0, 200.)) - 2000.).abs() < 0.02);
                    assert!((plain(p.write(1, 1, edge, 200.)) - 20.).abs() < 0.02);
                });
            }
        }
    }
    #[test]
    fn false_and_true_half_frames() {
        // 960000 / exact binary64 BPM = 6804.5 - 5813/9927841047917914.
        // The old binary64 quotient rounds twice, changing the selected step.
        let bpm = 141.0831067675803_f64;
        assert_eq!(320. * 60. * 48000. / (bpm * 960.), 6804.5);
        let map = ConstantTempoMap::new(TempoBpm::new(bpm).unwrap(), 48000).unwrap();
        assert_eq!(map.ticks_to_samples(Ticks(320)).get(), 6804);
        // Swing 625/10^7 delays tick 320 to 16001/50. With this BPM the
        // exact frame is 6856.5 - 89/3284387881825426; at 120 it is 8000.5.
        let swung = 140.02187705097353_f64;
        assert_eq!(320.02 * 60. * 48000. / (swung * 960.), 6856.5);
        for (rate, tempo, swing, edge) in [
            (48000, bpm, 0., 6804),
            (48000, swung, 0.0000625, 6856),
            (48000, 120., 0.0000625, 8001),
            (44100, 96., 0., 9188), // 320 * 44100 / (16 * 96) = 9187.5
        ] {
            let mut v = payload();
            v["modulators"][0]["source"]["swing"] = json!(swing);
            let mut p = resolve(&track(), v, &[])
                .compile(rate, tempo, 2, &[])
                .unwrap();
            crate::alloc_guard::assert_no_alloc(|| {
                p.push(edge - 1, &[]);
                p.push(edge, &[]);
                p.push(0, &[]);
                assert!((plain(p.write(0, 2, edge - 1, 200.)) - 2000.).abs() < 0.02);
                assert!((plain(p.write(1, 1, edge, 200.)) - 20.).abs() < 0.02);
            });
        }
    }
    #[test]
    fn signed_fractional_clock_matches_rescaled_core() {
        // Independent oracle: a tick at 1/50 rate lasts 1/50 of a tick at
        // the real rate. Exercise both signs including the half-away ties.
        for rate in [44100, 48000, 192000] {
            for bpm in [20., 96., 120., 140.02187705097353, 141.0831067675803, 999.] {
                let clock = Timeline::new(rate, bpm).unwrap();
                let oracle = ConstantTempoMap::new(TempoBpm::new(bpm).unwrap(), rate / 50).unwrap();
                crate::alloc_guard::assert_no_alloc(|| {
                    for units in [-16001i64, -16000, -1, 0, 1, 16000, 16001, 9999999999] {
                        let expected = oracle.ticks_to_samples(Ticks(units)).get();
                        for at in expected - 1..=expected + 1 {
                            assert_eq!(
                                clock.starts_at(
                                    at,
                                    units.div_euclid(50),
                                    units.rem_euclid(50) * 200000
                                ),
                                at == expected
                            );
                        }
                    }
                });
            }
        }
    }
    #[test]
    fn rounded_and_delayed() {
        let mut p = resolve(&track(), payload(), &[])
            .compile(48000, 140., 1, &[])
            .unwrap();
        crate::alloc_guard::assert_no_alloc(|| {
            p.push(-1, &[]);
            assert_eq!(p.write(0, 0, -1, 200.), None);
            p.push(6856, &[]);
            assert!((plain(p.write(0, 0, 6856, 200.)) - 2000.).abs() < 0.02);
            p.push(6857, &[]);
            assert!((plain(p.write(0, 0, 6857, 400.)) - 40.).abs() < 0.02);
            p.push(0, &[]);
            assert!((plain(p.write(1, 1, 6857, 400.)) - 40.).abs() < 0.02);
            assert_eq!(p.write(1, 1, 6856, 400.), None);
        });
    }
    #[test]
    fn resize_and_reroute() {
        let key = TrackId::from_u128(2);
        let mut v = payload();
        v["modulators"][0]["source"] = follower(key);
        let build = |lag| {
            resolve(&track(), v.clone(), &[key])
                .compile(48000, 120., lag, &[(key, 64)])
                .unwrap()
        };
        let (mut a, mut b, mut c, mut d) = (build(2), build(5), build(1), build(1));
        crate::alloc_guard::assert_no_alloc(|| {
            for t in 0..480 {
                a.push(t, &[[1.; 2]]);
            }
            b.transfer(&mut a);
            assert_eq!(b.write(0, 3, 476, 200.), None);
            assert!(plain(b.write(0, 2, 477, 200.)) > 1900.);
            b.push(0, &[[0.; 2]]);
            c.transfer(&mut b);
            assert_eq!(c.write(0, 2, 478, 200.), None);
            assert!(plain(c.write(0, 1, 479, 200.)) > 1900.);
            assert!(plain(c.write(0, 0, 0, 200.)) > 1900.);
            d.transfer_matching(&mut c, |k| k != key);
            assert_eq!(d.write(0, 0, 0, 200.), None);
            d.push(1, &[[0.; 2]]);
            assert!((plain(d.write(0, 0, 1, 200.)) - 20.).abs() < 0.02);
        });
    }

    #[test]
    fn key_order_and_transfer() {
        let [a, b] = [2, 3].map(TrackId::from_u128);
        let build = |paths: &[(TrackId, usize)]| {
            let mut v = payload();
            v["modulators"] = json!([{"slot":7,"source":follower(a),"targets":[target(7)]},{"slot":1,"source":follower(b),"targets":[target(8)]}]);
            resolve(&track(), v, &[a, b])
                .compile(48000, 120., 1, paths)
                .unwrap()
        };
        let mut p = build(&[(b, 0), (a, 64)]);
        let mut next = build(&[(a, 64), (b, 0)]);
        let mut changed = build(&[(a, 65), (b, 0)]);
        crate::alloc_guard::assert_no_alloc(|| {
            for t in 0..480 {
                p.push(t, &[[0.; 2], [0., 1.]])
            }
            assert!(plain(p.write(0, 0, 479, 200.)) > 1900.);
            assert!((plain(p.write(1, 0, 479, 200.)) - 20.).abs() < 0.02);
            next.transfer(&mut p);
            next.push(480, &[[0.; 2]; 2]);
            assert!(plain(next.write(0, 1, 479, 200.)) > 1900.);
            assert!(plain(next.write(0, 0, 480, 200.)) > 1900.);
            changed.transfer(&mut next);
            changed.push(481, &[[0.; 2]; 2]);
            assert!((plain(changed.write(0, 0, 481, 200.)) - 20.).abs() < 0.02);
        });
    }

    #[test]
    fn reinstatement_and_flow() {
        let make = |d: DeviceSlot| {
            resolve(
                &track().with_devices(vec![d.into(), filter(8).into()]),
                payload(),
                &[],
            )
            .compile(48000, 120., 0, &[])
            .unwrap()
        };
        let mut p = make(filter(7));
        for (i, d) in [
            filter(7),
            filter(9),
            filter(7).with_enabled(false),
            filter(7),
        ]
        .into_iter()
        .enumerate()
        {
            let mut next = make(d);
            next.transfer(&mut p);
            p = next;
            let active = i == 0 || i == 3;
            assert_eq!(p.active(), if active { 2 } else { 1 });
            for (t, base, want) in [(0, 200., 2000.), (6000, 300., 3000.), (12000, 400., 40.)] {
                p.push(t, &[]);
                for (j, dest) in p.destinations().enumerate() {
                    let Destination::Device { device, .. } = dest else {
                        panic!()
                    };
                    assert_eq!(
                        device,
                        DeviceId::from_u128(if active && j == 0 { 7 } else { 8 })
                    );
                    assert!((plain(p.write(j, 0, t, base)) - want).abs() < 0.02);
                }
            }
        }
    }
    #[test]
    fn forge_sum() {
        use rizz_dsp::forge::params::Descriptor;
        struct Global([Descriptor; 1]);
        impl Registry for Global {
            fn descriptors(&self) -> &[Descriptor] {
                &self.0
            }
            fn resolve(&self, key: &str) -> Option<ParamId> {
                (key == self.0[0].key).then_some(ParamId(0))
            }
        }
        let k = "forge.filter1.cutoff";
        let g = Global([Descriptor {
            key: k,
            unit: "Hz",
            min: 20.,
            max: 20000.,
            default: 800.,
            taper: Taper::Log,
            smoothing_ms: 0.,
            help: "",
        }]);
        for (depth, offset) in [(0.75, 1.5), (-0.75, 0.)] {
            let slots=[(7,depth),(0,0.75)].map(|(slot,d)|json!({"slot":slot,"source":steps(),"targets":[{"param":k,"depth":d,"polarity":"bipolar"}]}));
            let t = track().with_passthrough(Passthrough::from_json(
                json!({(KEY):{"version":1,"modulators":slots}}).to_string(),
            ));
            let mut p = Owner {
                track: &t,
                keys: &BTreeSet::new(),
                forge: Some(&g),
            }
            .resolve()
            .compile(48000, 120., 0, &[])
            .unwrap();
            p.push(0, &[]);
            assert_eq!(
                p.write(0, 0, 0, 743.125),
                Some(Write::Forge {
                    base: 743.125,
                    offset
                })
            );
            assert_eq!(
                p.write(0, 0, 0, f32::NAN),
                Some(Write::Forge { base: 800., offset })
            );
        }
    }
    fn sine() -> Value {
        json!({"type":"lfo","shape":"sine","sync":"1/8T","retrigger":"transport"})
    }
    // Real Filter and its smoother. The first range silently prepares state at
    // `start`; only the second range is audible. No Engine transport substitute.
    fn pcm(block: usize, start: usize, frames: usize, depth: f32) -> Vec<u32> {
        use rizz_core::processor::ParamBlock;
        let mut v = payload();
        let m = &mut v["modulators"][0];
        m["source"] = sine();
        m["targets"] = json!([target(7)]);
        m["targets"][0]["depth"] = json!(depth);
        let mut p = resolve(&track(), v, &[])
            .compile(48000, 120., 0, &[])
            .unwrap();
        let mut f = rizz_dsp::create_builtin(BuiltinKind::Filter).expect("Filter is available");
        f.set_sample_rate(48000, block);
        let params = ParamBlock::from_descs(f.params());
        let cutoff = f.params().iter().position(|d| d.key == "freq_hz").unwrap();
        let mut result = vec![0; frames];
        for (mut at, end) in [(0, start), (start, start + frames)] {
            while at < end {
                let stop = (at + block).min(end);
                crate::alloc_guard::assert_no_alloc(|| {
                    while at < stop {
                        for _ in 0..span(at as i64, stop - at) {
                            let t = at as i64;
                            p.push(t, &[]);
                            let value = p.write(0, 0, t, 800.).map_or(800., |w| plain(Some(w)));
                            params.set(cutoff, value);
                            let mut l = [(at % 240) as f32 / 120. - 1.];
                            let mut r = l;
                            f.process(&mut l, &mut r, 1, &params);
                            assert!(l[0].is_finite());
                            if at >= start {
                                result[at - start] = l[0].to_bits()
                            }
                            at += 1;
                        }
                    }
                });
            }
        }
        result
    }
    #[test]
    fn partitions() {
        assert_eq!([span(31, 64), span(32, 64), span(35, 3)], [1, 32, 3]);
        let reference = pcm(64, 0, 16001, 0.3);
        assert!(reference.windows(2).any(|x| x[0] != x[1]));
        assert!(reference != pcm(64, 0, 16001, 0.));
        for b in [17, 256, 480, 512, 4096] {
            assert!(reference == pcm(b, 0, 16001, 0.3), "block {b}");
        }
    }
    #[test]
    fn seek() {
        let tail = pcm(480, 8003, 1024, 0.3);
        assert!(tail.windows(2).any(|x| x[0] != x[1]));
        assert!(tail != pcm(480, 8003, 1024, 0.));
        assert!(tail == pcm(256, 0, 9027, 0.3)[8003..]);
    }
    #[test]
    fn full_plan() {
        assert!(crate::alloc_guard::is_installed());
        let key = TrackId::from_u128(99);
        let mut focus = follower(key);
        focus["focus_hz"] = json!(1000);
        let sources = [
            sine(),
            steps(),
            focus,
            json!({"type":"random","sync":"1/4D","mode":"smooth"}),
        ];
        let mut plans = Vec::new();
        for i in 1..=8 {
            let first = i * 10;
            let devices = (first..first + 8).map(|n| filter(n).into()).collect();
            let t = Track::new(TrackId::from_u128(i), "stress", Rgb::new(0, 0, 0))
                .with_devices(devices);
            let targets: Vec<_> = (first..first + 8).map(target).collect();
            let slots: Vec<_> = (0usize..8)
                .map(|slot| json!({"slot":slot,"source":sources[slot%4],"targets":targets}))
                .collect();
            let resolved = resolve(&t, json!({"version":1,"modulators":slots}), &[key]);
            plans.push(resolved.compile(48000, 120., 31, &[(key, 0)]).unwrap());
        }
        assert_eq!(plans.iter().map(Plan::active).sum::<usize>(), 512);
        crate::alloc_guard::assert_no_alloc(|| {
            for t in 0..513 {
                for p in &mut plans {
                    p.push(t, &[[f32::INFINITY, if t % 2 == 0 { 1. } else { -1. }]]);
                    for j in 0..8 {
                        let x = plain(p.write(j, 0, t, 200.));
                        assert!((20.0..=20000.).contains(&x));
                        if t == 0 {
                            assert_ne!(x, 200.)
                        }
                    }
                }
            }
        });
        for p in &mut plans {
            p.reset();
            assert_eq!(p.write(0, 0, 512, 200.), None);
        }
    }
    #[test]
    fn closed_codec() {
        assert!(check_size(&Value::String("é".repeat(65535))).is_ok());
        assert!(check_size(&Value::String("é".repeat(65535) + "x")).is_err());
        let mut v = payload();
        assert!(decode(&v).is_ok());
        let m = v["modulators"][0].clone();
        v["modulators"] = json!([m, m]);
        assert!(decode(&v).err().unwrap().contains("[1].slot"));
        for (path, bad) in [
            ("/version", json!(2)),
            ("/modulators/0/slot", json!(8)),
            ("/modulators/0/targets/1", target(7)),
            ("/modulators/0/targets/1/depth", json!(1e-80)),
            ("/modulators/0/source/sync", json!("1/04")),
            ("/modulators/0/source/steps/0/value", json!(1.000000001)),
        ] {
            let mut v = payload();
            *v.pointer_mut(path).unwrap() = bad;
            assert!(decode(&v).is_err(), "{path}");
        }
        let mut v = payload();
        v["modulators"][0]["source"]["pattern"] = json!(null);
        assert!(decode(&v).is_err());
    }

    #[test]
    fn atomic_and_opaque() {
        let t =
            track().with_passthrough(Passthrough::from_json(json!({"sibling":[1]}).to_string()));
        let key = TrackId::from_u128(2);
        let keys = BTreeSet::from([key]);
        let owner = Owner {
            track: &t,
            keys: &keys,
            forge: None,
        };
        let edit = |v| owner.edit(v, &[(t.id(), key)], &[], |_| vec![t.id()]);
        let mut v = payload();
        v["modulators"][0]["targets"][1] = target(90);
        assert!(edit(v).err().unwrap().contains("targets[1]"));
        let mut v = payload();
        v["modulators"][0]["source"] = follower(key);
        assert!(edit(v).err().unwrap().contains("cycle"));
        let saved = t.clone().with_passthrough(edit(payload()).unwrap());
        assert_eq!(data(&saved).unwrap()["sibling"], json!([1]));
        assert!(read(&t).unwrap().is_none());
        let future = t.clone().with_passthrough(Passthrough::from_json(
            json!({(KEY):{"version":2}}).to_string(),
        ));
        let opaque = Owner {
            track: &future,
            ..owner
        };
        assert_eq!(opaque.resolve().active(), 0);
        assert!(opaque.edit(payload(), &[], &[], |_| vec![]).is_err());
    }
    fn follower(key: TrackId) -> Value {
        json!({"type":"follower","from":key,"attack_ms":1,"release_ms":100,"gain_db":0})
    }
    #[test]
    fn graph_union() {
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(TrackId::from_u128);
        let mut edges = vec![
            ((a, 0), b, a),
            ((a, 0), b, d),
            ((c, 1), a, c),
            ((b, 2), c, b),
            ((e, 0), e, e),
            ((d, 1), a, d),
        ];
        for _ in 0..2 {
            let rejected = cycles(&[(a, b)], &edges);
            assert_eq!(
                rejected.into_iter().collect::<Vec<_>>(),
                [(a, 0), (b, 2), (c, 1), (e, 0)]
            );
            edges.reverse();
        }
        let mut v = payload();
        v["modulators"][0]["source"] = follower(b);
        let t = track();
        assert_eq!(resolve(&t, v.clone(), &[]).active(), 0);
        let mut resolved = resolve(&t, v, &[b]);
        assert_eq!(cycles(&[], &[((a, 3), a, c)]), BTreeSet::from([(a, 3)]));
        let mut empty = resolve(&t, payload(), &[]);
        assert!(empty.expand(|_| vec![]).is_empty());
        assert_eq!(empty.active(), 0);
        let deps = resolved.dependencies(|_| vec![a, c]);
        assert_eq!(deps.len(), 2);
        let disabled = cycles(&[(c, b)], &deps);
        resolved.prune(&disabled);
        assert_eq!(resolved.active(), 0);
        assert!(resolved.dependencies(|_| vec![a, c]).is_empty());
    }
}
