use super::Seed;

#[derive(Clone, Copy)]
pub enum Mode {
    Poly,
    Mono,
    Legato,
}

#[derive(Clone, Copy)]
pub struct VoiceParams {
    pub mode: Mode,
    pub polyphony: u8,
    pub glide_s: f32,
    pub legato_only: bool,
    pub constant_rate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceId {
    pub slot: u8,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub lane: u8,
    pub seed: Seed,
    pub velocity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gate {
    Start {
        id: VoiceId,
        note: Note,
        stolen: Option<VoiceId>,
    },
    Retarget {
        id: VoiceId,
        note: Note,
        retrigger: bool,
    },
    Release(VoiceId),
    None,
}

pub trait VoiceManager: Send + Sized {
    fn prepare(sample_rate: u32, params: VoiceParams) -> Self;
    /// Global pitch offset in semitones. Implementations default to no offset.
    fn pitch_bend(&mut self, _semitones: f32) {}
    fn on(&mut self, lane: u8, seed: Seed, velocity: f32) -> Gate;
    fn off(&mut self, lane: u8) -> Gate;
    /// Update before advance; seed a new slot from VoiceParams until then.
    fn glide(&mut self, id: VoiceId, seconds: f32);
    /// Report ENV1 after rendering. Stale generations must be ignored.
    fn feedback(&mut self, id: VoiceId, level: f32, finished: bool);
    /// Advance one sample and visit active voices (slot, fractional MIDI pitch, gain).
    fn advance(&mut self, visit: impl FnMut(VoiceId, f32, f32));
}

#[derive(Clone, Copy)]
struct Voice {
    id: VoiceId,
    note: Note,
    released: Option<u64>,
    level: f32,
    start: f64,
    progress: f64,
    seconds: f32,
}

impl Voice {
    fn pitch(&self) -> f64 {
        self.start + (f64::from(self.note.seed.key) - self.start) * self.progress
    }
    fn retarget(&mut self, note: Note, mode: Mode) -> Gate {
        self.start = self.pitch();
        self.progress = 0.;
        self.note = note;
        Gate::Retarget {
            id: self.id,
            note,
            retrigger: matches!(mode, Mode::Mono),
        }
    }
}

pub struct Voices {
    occupied_end: usize,
    params: VoiceParams,
    rate: f64,
    serial: u64,
    slots: [Option<Voice>; 32],
    held: [Option<(u64, Note)>; 32],
    previous: Option<f64>,
    bend: f32,
}

impl Voices {
    fn current(&mut self, id: VoiceId) -> Option<&mut Voice> {
        self.slots
            .get_mut(usize::from(id.slot))?
            .as_mut()
            .filter(|v| v.id == id)
    }
}

impl VoiceManager for Voices {
    fn prepare(sample_rate: u32, mut params: VoiceParams) -> Self {
        params.polyphony = if matches!(params.mode, Mode::Poly) {
            params.polyphony.clamp(1, 32)
        } else {
            1
        };
        Self {
            occupied_end: 0,
            params,
            rate: f64::from(sample_rate.max(1)),
            serial: 0,
            slots: [None; 32],
            held: [None; 32],
            previous: None,
            bend: 0.,
        }
    }
    fn on(&mut self, lane: u8, seed: Seed, velocity: f32) -> Gate {
        let Some(binding) = self.held.get_mut(usize::from(lane)) else {
            return Gate::None;
        };
        if binding.is_some() {
            return Gate::None;
        }
        self.serial = self.serial.wrapping_add(1);
        let note = Note {
            lane,
            seed,
            velocity: if velocity.is_finite() {
                velocity.clamp(0., 1.)
            } else {
                0.
            },
        };
        *binding = Some((self.serial, note));
        let p = self.params;
        if !matches!(p.mode, Mode::Poly)
            && let Some(v) = &mut self.slots[0]
            && v.released.is_none()
        {
            return v.retarget(note, p.mode);
        }
        // Total order: free, oldest release, quietest held. Iterator keeps
        // the first minimum, so equal levels resolve in slot order.
        let Some((slot, entry)) = self
            .slots
            .iter_mut()
            .take(usize::from(p.polyphony))
            .enumerate()
            .min_by_key(|(_, v)| match v {
                None => (0, 0),
                Some(v) => match v.released {
                    Some(t) => (1, t),
                    None => (2, u64::from(v.level.to_bits())),
                },
            })
        else {
            return Gate::None;
        };
        self.occupied_end = self.occupied_end.max(slot + 1);
        let id = VoiceId {
            slot: slot as u8,
            generation: self.serial,
        };
        let overlap = self.held.iter().flatten().count() > 1;
        let stolen = entry.map(|victim| {
            if victim.released.is_none() {
                self.held[usize::from(victim.note.lane)] = None;
            }
            victim.id
        });
        let key = f64::from(seed.key);
        let start = if p.legato_only && !overlap {
            key
        } else {
            self.previous.unwrap_or(key)
        };
        self.previous = Some(key);
        *entry = Some(Voice {
            id,
            note,
            released: None,
            level: 0.,
            start,
            progress: 0.,
            seconds: p.glide_s,
        });
        Gate::Start { id, note, stolen }
    }
    fn off(&mut self, lane: u8) -> Gate {
        if self
            .held
            .get_mut(usize::from(lane))
            .and_then(Option::take)
            .is_none()
        {
            return Gate::None;
        }
        let Some(v) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|v| v.note.lane == lane && v.released.is_none())
        else {
            return Gate::None;
        };
        if !matches!(self.params.mode, Mode::Poly) {
            if let Some(&(_, note)) = self.held.iter().flatten().max_by_key(|(order, _)| *order) {
                return v.retarget(note, self.params.mode);
            }
            self.previous = Some(v.pitch());
        }
        self.serial = self.serial.wrapping_add(1);
        v.released = Some(self.serial);
        Gate::Release(v.id)
    }
    #[inline]
    fn glide(&mut self, id: VoiceId, seconds: f32) {
        if let Some(v) = self.current(id) {
            v.seconds = seconds;
        }
    }
    #[inline]
    fn feedback(&mut self, id: VoiceId, level: f32, finished: bool) {
        if let Some(v) = self.current(id) {
            v.level = level.abs().min(1.);
            if finished && v.released.is_some() {
                self.slots[usize::from(id.slot)] = None;
                while self.occupied_end > 0 && self.slots[self.occupied_end - 1].is_none() {
                    self.occupied_end -= 1;
                }
            }
        }
    }
    fn pitch_bend(&mut self, semitones: f32) {
        self.bend = if semitones.is_finite() {
            semitones.clamp(-24., 24.)
        } else {
            0.
        };
    }

    fn advance(&mut self, mut visit: impl FnMut(VoiceId, f32, f32)) {
        let bend = self.bend;
        for v in self.slots[..self.occupied_end].iter_mut().flatten() {
            if v.progress < 1. {
                let units = if self.params.constant_rate {
                    (f64::from(v.note.seed.key) - v.start).abs() / 12.
                } else {
                    1.
                };
                let frames = self.rate * f64::from(v.seconds.clamp(0., 2.)) * units;
                v.progress = if frames > 1. {
                    (v.progress + 1. / frames).min(1.)
                } else {
                    1.
                };
            }
            visit(v.id, (v.pitch() + f64::from(bend)) as f32, v.note.velocity);
        }
    }
}

/// Renderer-owned residual per slot. Capture last mixed slot output, including
/// any pending residual, before reusing that slot. No extra voice allocation.
pub trait StealFade {
    fn replace(&mut self, last_mixed: [f32; 2], sample_rate: u32);
    fn mix(&mut self, incoming: [f32; 2]) -> [f32; 2];
}
#[derive(Default)]
pub struct Fade {
    from: [f32; 2],
    remaining: u32,
    duration: u32,
}
impl StealFade for Fade {
    fn replace(&mut self, last_mixed: [f32; 2], sample_rate: u32) {
        self.from = last_mixed;
        self.duration = sample_rate.div_ceil(1000);
        self.remaining = self.duration;
    }
    #[inline]
    fn mix(&mut self, incoming: [f32; 2]) -> [f32; 2] {
        self.remaining = self.remaining.saturating_sub(1);
        if self.remaining == 0 {
            return incoming;
        }
        let t = f64::from(self.duration - self.remaining) / f64::from(self.duration);
        std::array::from_fn(|i| {
            (f64::from(self.from[i]) * (1. - t) + f64::from(incoming[i]) * t) as f32
        })
    }
}

#[test]
fn live_glide_and_held_priority() {
    for mode in [Mode::Mono, Mode::Legato] {
        let mut v = Voices::prepare(
            48000,
            VoiceParams {
                mode,
                polyphony: 32,
                glide_s: 1.,
                legato_only: true,
                constant_rate: true,
            },
        );
        let first = Seed {
            note_tick: 0,
            key: 48,
        };
        crate::alloc_guard::assert_no_alloc(|| {
            let Gate::Start { id, note, .. } = v.on(0, first, 1.) else {
                panic!()
            };
            let retrigger = matches!(mode, Mode::Mono);
            v.on(1, first, 0.5);
            v.on(
                2,
                Seed {
                    note_tick: 1,
                    key: 72,
                },
                1.,
            );
            assert_eq!(v.off(1), Gate::None);
            let mut pitch = 0.;
            for (time, expected) in [(1., 54.), (0.5, 66.), (0., 72.)] {
                for _ in 0..24000 {
                    v.glide(id, time);
                    v.advance(|_, p, _| pitch = p);
                }
                assert_eq!(pitch, expected);
            }
            assert_eq!(
                v.off(2),
                Gate::Retarget {
                    id,
                    note,
                    retrigger
                }
            );
            assert_eq!(v.off(0), Gate::Release(id));
            let Gate::Start {
                id: new, stolen, ..
            } = v.on(0, first, 1.)
            else {
                panic!()
            };
            assert_eq!(stolen, Some(id));
            v.feedback(id, 1., true);
            assert_eq!(v.off(0), Gate::Release(new));
        });
    }
}

#[test]
fn v5_legato_glide_duration() {
    let mut voices = Voices::prepare(
        48000,
        VoiceParams {
            mode: Mode::Legato,
            polyphony: 1,
            glide_s: 0.1,
            legato_only: true,
            constant_rate: false,
        },
    );
    voices.on(
        0,
        Seed {
            note_tick: 0,
            key: 60,
        },
        1.,
    );
    for _ in 0..2400 {
        voices.advance(|_, _, _| {});
    }
    voices.on(
        1,
        Seed {
            note_tick: 96,
            key: 72,
        },
        1.,
    );
    let mut arrival = None;
    for frame in 1..=4848 {
        voices.advance(|_, pitch, _| {
            if (pitch - 72.).abs() < 0.001 {
                arrival.get_or_insert(frame);
            }
        });
    }
    assert!(matches!(arrival, Some(4752..=4848)), "arrival {arrival:?}");
}

#[test]
fn v5_equal_key_lane_reuse_and_repeat_steal() {
    let mut v = Voices::prepare(
        48000,
        VoiceParams {
            mode: Mode::Poly,
            polyphony: 2,
            glide_s: 0.,
            legato_only: false,
            constant_rate: false,
        },
    );
    let start = |v: &mut Voices, lane, note_tick, expected| {
        let seed = Seed { note_tick, key: 60 };
        let Gate::Start { id, note, stolen } = v.on(lane, seed, 0.75) else {
            panic!("missing gate")
        };
        assert_eq!(
            note,
            Note {
                lane,
                seed,
                velocity: 0.75
            }
        );
        assert_eq!(stolen, expected);
        if let Some(old) = stolen {
            assert_eq!(id.slot, old.slot);
            assert_ne!(id, old);
        }
        id
    };
    let a = start(&mut v, 0, 0, None);
    assert_eq!(v.off(0), Gate::Release(a));
    v.advance(|_, _, _| {});
    v.feedback(a, 0.8, false);
    let b = start(&mut v, 0, 1, None);
    assert_ne!(a.slot, b.slot);
    assert_eq!(v.off(0), Gate::Release(b));
    v.advance(|_, _, _| {});
    v.feedback(b, 0.1, false);
    // Oldest release wins even though it is louder.
    let c = start(&mut v, 0, 2, Some(a));
    let d = start(&mut v, 1, 2, Some(b));
    v.advance(|_, _, _| {});
    v.feedback(c, 0.2, false);
    v.feedback(d, 0.6, false);
    v.feedback(a, 0., true); // stale completion must not free c
    let e = start(&mut v, 2, 3, Some(c));
    assert_eq!(v.off(0), Gate::None);
    assert_eq!(v.off(2), Gate::Release(e));
    v.feedback(e, 0., true);
    assert_eq!(start(&mut v, 2, 4, None).slot, e.slot);
}

#[test]
fn fade_survives_early_completion_and_recapture() {
    crate::alloc_guard::assert_no_alloc(|| {
        let mut fade = Fade::default();
        fade.replace([1., -1.], 44100);
        let last = fade.mix([-1., 1.]);
        assert!((last[0] - 43. / 45.).abs() < 1e-6);
        fade.replace(last, 44100);
        for _ in 1..45 {
            let [l, r] = fade.mix([0.; 2]);
            assert!(l > 0. && r == -l);
        }
        assert_eq!(fade.mix([0.; 2]), [0.; 2]);
    });
}

#[test]
fn occupied_extent_tracks_holes_release_steal_and_reuse() {
    let mut v = Voices::prepare(
        48000,
        VoiceParams {
            mode: Mode::Poly,
            polyphony: 32,
            glide_s: 0.,
            legato_only: false,
            constant_rate: false,
        },
    );
    let seed = Seed {
        note_tick: 0,
        key: 60,
    };
    crate::alloc_guard::assert_no_alloc(|| {
        for lane in 0..32 {
            v.on(lane, seed, 1.);
        }
        let Gate::Release(old) = v.off(31) else {
            panic!()
        };
        let Gate::Start { id, stolen, .. } = v.on(31, seed, 1.) else {
            panic!()
        };
        assert_eq!(stolen, Some(old));
        v.feedback(old, 0., true);
        for lane in 1..31 {
            let Gate::Release(mid) = v.off(lane) else {
                panic!()
            };
            v.feedback(mid, 0., true);
        }
        let mut seen = 0u32;
        v.advance(|voice, _, _| seen |= 1 << voice.slot);
        assert_eq!(seen, 0x80000001);
        v.off(31);
        v.feedback(id, 0., true);
        assert_eq!(v.occupied_end, 1);
        v.on(7, seed, 1.);
        assert_eq!(v.occupied_end, 2);
    });
}

#[test]
fn guarded_full_stack() {
    use super::{
        matrix::{Source, Sources},
        osc::{Osc, OscParams, Oscillator, Warp},
        tables::{CYCLE, TableBank, Tables},
    };
    let bank = Tables::build(&[std::array::from_fn(|i| {
        (std::f32::consts::TAU * i as f32 / CYCLE as f32).sin()
    })])
    .unwrap();
    let params = OscParams {
        pos: 1.,
        warp: Warp::Bend,
        amount: 1.,
        unison: 16,
        detune_cents: 100.,
        curve: 4.,
        spread: 1.,
        blend: 1.,
        random: 1.,
    };
    let render = |block| {
        let mut output = vec![[0f32; 2]; 4160];
        let mut osc: [Osc; 32] = std::array::from_fn(|_| Osc::default());
        let mut fades: [Fade; 32] = std::array::from_fn(|_| Fade::default());
        let mut last = [[0.; 2]; 32];
        let mut ids = [VoiceId {
            slot: 0,
            generation: 0,
        }; 32];
        let mut v = Voices::prepare(
            48000,
            VoiceParams {
                mode: Mode::Poly,
                polyphony: 32,
                glide_s: 2.,
                legato_only: false,
                constant_rate: false,
            },
        );
        crate::alloc_guard::assert_no_alloc(|| {
            for (b, chunk) in output.chunks_mut(block).enumerate() {
                for (i, out) in chunk.iter_mut().enumerate() {
                    let t = b * block + i;
                    if matches!(t, 0 | 4090 | 4096) {
                        for lane in 0..32 {
                            if t != 0 {
                                assert!(matches!(v.off(lane), Gate::Release(_)));
                            }
                            let seed = Seed {
                                key: if lane % 2 == 0 { 0 } else { 127 },
                                note_tick: t as i64,
                            };
                            let Gate::Start { id, note, stolen } = v.on(lane, seed, 1.) else {
                                panic!()
                            };
                            let j = usize::from(id.slot);
                            if t != 0 {
                                assert_eq!(stolen, Some(ids[j]));
                                fades[j].replace(last[j], 48000);
                            }
                            let mut sources = Sources::default();
                            sources.note(note);
                            assert!(sources.read(Source::Random).abs() <= 1.);
                            osc[j].reset(seed);
                        }
                    }
                    let mut count = 0;
                    v.advance(|id, pitch, gain| {
                        let j = usize::from(id.slot);
                        assert_eq!(j, count);
                        count += 1;
                        ids[j] = id;
                        let hz = 440. * 2f64.powf((f64::from(pitch) - 69.) / 12.);
                        let raw = osc[j].next(&bank, hz / 48000., params);
                        last[j] = fades[j].mix(raw.map(|x| x * gain));
                        for (sum, x) in out.iter_mut().zip(last[j]) {
                            *sum += x;
                        }
                    });
                    assert_eq!(count, 32);
                    for id in ids {
                        v.feedback(id, 1., false);
                    }
                    assert!(out.iter().all(|x| x.is_finite() && x.abs() < 1024.));
                }
            }
        });
        output
    };
    let expected = render(64);
    assert!(expected.iter().flatten().any(|x| x.abs() > 0.01));
    for n in [256, 480, 512, 4096] {
        assert!(expected == render(n));
    }
}

#[test]
fn v5_repeat_steal_retains_last_mixed_sample() {
    let mut fade = <Fade as Default>::default();
    let mut mixed = [1., -1.];
    for duration in [12, 48] {
        fade.replace(mixed, 48000);
        let from = mixed;
        for frame in 1..=duration {
            mixed = fade.mix([0.; 2]);
            for ch in 0..2 {
                let expected = from[ch] * (1. - frame as f32 / 48.);
                assert!((mixed[ch] - expected).abs() < 1e-6, "frame {frame}");
            }
        }
    }
    assert_eq!(mixed, [0.; 2]);
}
