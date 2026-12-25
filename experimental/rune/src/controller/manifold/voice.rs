//! Studio binding for the native instrument. The adapter owns all synthesis.
use super::{
    Attack, Instrument, Values,
    print::{Block, Prepared, Request},
};
use crate::controller::monitor::{BLOCK, Input};
use anyhow::{Result, ensure};
use rizz_manifold_instrument::{
    InstrumentEvent as Event, MAX_EVENTS_PER_BLOCK, PrepareConfig, PreparedInstrument, TimedEvent,
};

/// The existing dry monitor multiplies the summed output by 0.25. Bowed
/// voices sustain through the whole chord, unlike decaying plucked attacks.
/// Match the cue on print without altering the saved patch or voice dynamics.
pub(crate) const BOW_PRINT_GAIN: f32 = 0.25;

fn prepare(rate: u32, base: Values) -> Result<PreparedInstrument> {
    let mut voice = PreparedInstrument::prepare(PrepareConfig::new(rate as f32, BLOCK))?;
    for (key, value) in [
        ("decay", base.decay),
        ("brightness", base.brightness),
        ("pickPosition", base.pick_position),
        ("stiffness", base.stiffness),
        ("bowPressure", base.bow_pressure),
        ("stereoWidth", base.stereo_width),
        ("level", base.level),
    ] {
        voice.set_control(key, value)?;
    }
    Ok(voice)
}

impl Attack {
    fn note_on(self, occurrence_id: u64, pitch_midi: f32, velocity: f32) -> Event {
        match self {
            Self::Pluck => Event::NoteOn {
                occurrence_id,
                pitch_midi,
                velocity,
            },
            Self::Bow => Event::BowNoteOn {
                occurrence_id,
                pitch_midi,
                velocity,
            },
        }
    }
}

impl Request {
    /// Run on the print worker only. Duplicate pitches have independent gates.
    pub fn render_native(self) -> Result<Prepared> {
        let mut voice = prepare(self.rate(), self.base())?;
        let attack = self.attack();
        self.render(|block| {
            let mut block = block;
            dry_block(&mut voice, attack, &mut block)?;
            if attack == Attack::Bow {
                for sample in block.left.iter_mut().chain(block.right.iter_mut()) {
                    *sample *= BOW_PRINT_GAIN;
                }
            }
            Ok(())
        })
    }
}

fn dry_block(voice: &mut PreparedInstrument, attack: Attack, block: &mut Block<'_>) -> Result<()> {
    let mut remaining = block.edges;
    let mut pos = 0;
    while pos < block.controls.len() {
        let values = block.controls[pos];
        let current = voice.controls();
        if current.decay != values.decay {
            voice.set_control("decay", values.decay)?;
        }
        if current.brightness != values.brightness {
            voice.set_control("brightness", values.brightness)?;
        }
        let at = block.start + pos as i64;
        let count = remaining.partition_point(|edge| edge.frame == at);
        ensure!(
            count <= MAX_EVENTS_PER_BLOCK,
            "More than 64 simultaneous note edges"
        );
        let mut events = [TimedEvent::new(0, Event::Reset); MAX_EVENTS_PER_BLOCK];
        for (to, edge) in events.iter_mut().zip(&remaining[..count]) {
            // Reserve zero for no owner, preserving all signed 32-bit IDs.
            let occurrence_id = u64::from(edge.occurrence as u32) + 1;
            to.event = match edge.velocity {
                Some(v) => attack.note_on(occurrence_id, f32::from(edge.key), f32::from(v) / 127.),
                None => Event::NoteOff { occurrence_id },
            };
        }
        remaining = &remaining[count..];
        let mut end = pos + 1;
        while end < block.controls.len()
            && block.controls[end] == values
            && remaining
                .first()
                .is_none_or(|e| e.frame > block.start + end as i64)
        {
            end += 1;
        }
        voice.process_planar(
            &events[..count],
            [&mut block.left[pos..end], &mut block.right[pos..end]],
        )?;
        pos = end;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
struct Key(u8, u8, i32);

/// A physical key may be struck again while an earlier instance is releasing
/// or sustained. Never reuse the key itself as an adapter occurrence ID.
pub struct Audition {
    voice: PreparedInstrument,
    pub(crate) attack: Attack,
    wheel_safe: (f32, f32),
    held: [Option<(Key, u64)>; 128],
    next: u64,
    idle: bool,
    pub(crate) owner: rizz_core::DeviceId,
    pub(crate) rate: u32,
}

impl Audition {
    pub(crate) fn update(&mut self, next: Values) -> bool {
        let old = self.voice.controls();
        for (key, was, value) in [
            ("decay", old.decay, next.decay),
            ("brightness", old.brightness, next.brightness),
            ("pickPosition", old.pick_position, next.pick_position),
            ("stiffness", old.stiffness, next.stiffness),
            ("bowPressure", old.bow_pressure, next.bow_pressure),
            ("stereoWidth", old.stereo_width, next.stereo_width),
            ("level", old.level, next.level),
        ] {
            if was != value && self.voice.set_control(key, value).is_err() {
                return false;
            }
        }
        true
    }

    pub fn prepare(state: &Instrument, rate: u32) -> Result<Box<Self>> {
        let voice = prepare(rate, state.base())?;
        let (lo, hi) = voice.supported_pitch_range_midi();
        Ok(Box::new(Self {
            voice,
            attack: state.attack(),
            wheel_safe: (lo + 2., hi - 2.),
            held: [None; 128],
            next: 1,
            idle: true,
            owner: state.instance(),
            rate,
        }))
    }
    pub(crate) fn is_idle(&self) -> bool {
        self.idle
    }
    pub(crate) fn panic(&mut self) {
        self.held.fill(None);
        self.idle = true;
        // Reset clears sustain and bend as well as held and releasing voices.
        let _ = self
            .voice
            .process_planar(&[TimedEvent::new(0, Event::Reset)], [&mut [0.], &mut [0.]]);
    }

    fn translate(&mut self, inputs: &[Input], out: &mut [TimedEvent]) -> Option<usize> {
        let mut n = 0;
        let mut push = |event| {
            *out.get_mut(n)? = TimedEvent::new(0, event);
            n += 1;
            Some(())
        };
        for &input in inputs {
            match input {
                Input::NoteOn {
                    channel,
                    pitch,
                    note_id,
                    velocity,
                    ..
                } if velocity != 0. => {
                    let key = Key(channel, pitch, note_id);
                    // A full +/-2 semitone wheel sweep must stay in range.
                    let pitch_midi = f32::from(pitch);
                    if pitch_midi < self.wheel_safe.0 || pitch_midi > self.wheel_safe.1 {
                        return None;
                    }
                    let i = self
                        .held
                        .iter()
                        .position(|x| x.is_some_and(|(k, _)| k == key))
                        .or_else(|| self.held.iter().position(Option::is_none))?;
                    if let Some((_, occurrence_id)) = self.held[i] {
                        push(Event::NoteOff { occurrence_id })?;
                    }
                    let occurrence_id = self.next;
                    self.next = self.next.checked_add(1)?;
                    self.held[i] = Some((key, occurrence_id));
                    push(self.attack.note_on(occurrence_id, pitch_midi, velocity))?;
                }
                Input::NoteOff {
                    channel,
                    pitch,
                    note_id,
                    ..
                }
                | Input::NoteOn {
                    channel,
                    pitch,
                    note_id,
                    ..
                } => {
                    let key = Key(channel, pitch, note_id);
                    if let Some(slot) = self
                        .held
                        .iter_mut()
                        .find(|x| x.is_some_and(|(k, _)| k == key))
                    {
                        let (_, occurrence_id) = slot.take()?;
                        push(Event::NoteOff { occurrence_id })?;
                    }
                }
                Input::AllNotesOff { .. } => {
                    for slot in &mut self.held {
                        if let Some((_, occurrence_id)) = slot.take() {
                            push(Event::NoteOff { occurrence_id })?;
                        }
                    }
                }
                Input::Panic { .. } => {
                    self.held.fill(None);
                    push(Event::Reset)?;
                }
                Input::Bend { value, .. } => push(Event::PitchBend {
                    semitones: value * 2.,
                })?,
                Input::Sustain { on, .. } => push(Event::SustainPedal { down: on })?,
                // These controls are explicitly unavailable in the Studio monitor.
                // Never let an unsupported CC discard a simultaneous note-off.
                Input::Wheel { .. } | Input::Pressure { .. } => {}
            }
        }
        Some(n)
    }

    pub(crate) fn process(
        &mut self,
        inputs: &[Input],
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<(), ()> {
        let mut events = [TimedEvent::new(0, Event::Reset); MAX_EVENTS_PER_BLOCK];
        let n = self.translate(inputs, &mut events).ok_or(())?;
        let report = self
            .voice
            .process_planar(&events[..n], [left, right])
            .map_err(|_| ())?;
        self.idle = report.voices_active_at_end == 0;
        Ok(())
    }
}
