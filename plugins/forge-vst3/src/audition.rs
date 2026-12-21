use rizz_engine::forge_live::{AdapterEvent, RenderState, push_adapter};
use std::cell::UnsafeCell;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicU32, AtomicUsize};
use std::sync::{Mutex, MutexGuard};
use vst3::Steinberg::Vst::NoteIDUserRange_;

const AUDITION_QUEUE_CAPACITY: usize = 128;
const AUDITION_RELEASE_RESERVE: usize = 48;
pub(crate) const AUDITION_MANUAL_SLOTS: usize = 31;
pub(crate) const AUDITION_COMPARE_SLOT: usize = 31;
const AUDITION_COMPARE_PHASE_MS: u64 = 375;
const AUDITION_COMPARE_GAP_MS: u64 = 125;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AuditionCommand {
    None,
    NoteOn {
        token: u64,
        key: u8,
        velocity: u8,
        note_id: i32,
    },
    NoteOff {
        token: u64,
        key: u8,
        note_id: i32,
    },
    Compare {
        key: u8,
        soft_velocity: u8,
        hard_velocity: u8,
        note_id: i32,
    },
    Pressure {
        token: u64,
        value: f32,
    },
    PressureReset {
        token: u64,
    },
}

impl AuditionCommand {
    fn is_release(self) -> bool {
        matches!(self, Self::NoteOff { .. } | Self::PressureReset { .. })
    }
}

struct AuditionQueue {
    slots: [UnsafeCell<AuditionCommand>; AUDITION_QUEUE_CAPACITY],
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl AuditionQueue {
    fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| UnsafeCell::new(AuditionCommand::None)),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComparePhase {
    SoftOff,
    HardOn,
    HardOff,
}

#[derive(Clone, Copy, Debug)]
struct CompareState {
    key: u8,
    hard_velocity: u8,
    note_id: i32,
    phase: ComparePhase,
    next_frame: u64,
}

struct AuditionAudioState {
    clock: u64,
    reset_generation: u64,
    compare: Option<CompareState>,
    pressure: Option<(u64, f32)>,
}

const AUDITION_NOTE_ID_BASE: i32 = NoteIDUserRange_::kNoteIDUserRangeUpperBound;
const AUDITION_MANUAL_SLOT_MASK: u32 = (1 << AUDITION_MANUAL_SLOTS) - 1;
const _: () = assert!(
    AUDITION_NOTE_ID_BASE - AUDITION_COMPARE_SLOT as i32
        >= NoteIDUserRange_::kNoteIDUserRangeLowerBound
);

/// Bounded control-to-audio audition router. Control-side publication is
/// serialized because hosts may create more than one editor view; the audio
/// side never takes that mutex, allocates, or scans unbounded input.
pub(crate) struct AuditionRouter {
    queue: AuditionQueue,
    producer: Mutex<()>,
    manual_slots: AtomicU32,
    sample_rate: AtomicU32,
    audio: UnsafeCell<AuditionAudioState>,
}

unsafe impl Send for AuditionRouter {}
unsafe impl Sync for AuditionRouter {}

impl Default for AuditionRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditionRouter {
    pub(crate) fn new() -> Self {
        Self {
            queue: AuditionQueue::new(),
            producer: Mutex::new(()),
            manual_slots: AtomicU32::new(0),
            sample_rate: AtomicU32::new(48_000),
            audio: UnsafeCell::new(AuditionAudioState {
                clock: 0,
                reset_generation: 0,
                compare: None,
                pressure: None,
            }),
        }
    }

    /// Allocate a cross-editor manual slot. Slot ownership, rather than
    /// editor identity, is what keeps simultaneous holds in multiple views
    /// inside the bounded VST3 plug-in user note-ID range.
    pub(crate) fn allocate_manual_slot(&self) -> Option<usize> {
        loop {
            let used = self.manual_slots.load(Acquire);
            let free = !used & AUDITION_MANUAL_SLOT_MASK;
            if free == 0 {
                return None;
            }
            let slot = free.trailing_zeros() as usize;
            if self
                .manual_slots
                .compare_exchange_weak(used, used | (1 << slot), Acquire, Acquire)
                .is_ok()
            {
                return Some(slot);
            }
        }
    }

    pub(crate) fn release_manual_slot(&self, slot: usize) {
        if slot < AUDITION_MANUAL_SLOTS {
            self.manual_slots.fetch_and(!(1 << slot), Release);
        }
    }

    /// VST3 reserves note IDs -10000..=-1000 for plug-in-generated notes.
    /// Using that range keeps editor playback out of the host's non-negative
    /// note-ID namespace while retaining exact identity matching.
    pub(crate) fn note_id(&self, slot: usize) -> i32 {
        AUDITION_NOTE_ID_BASE - i32::try_from(slot.min(AUDITION_COMPARE_SLOT)).unwrap_or(0)
    }

    fn producer_lock(&self) -> MutexGuard<'_, ()> {
        self.producer.lock().unwrap()
    }

    /// Atomically publish a command batch or reject it whole. Non-release
    /// commands always leave reserve space for future exact-token releases.
    pub(crate) fn push_commands(&self, commands: &[AuditionCommand]) -> bool {
        if commands.is_empty() {
            return true;
        }
        if commands.len() > AUDITION_QUEUE_CAPACITY {
            return false;
        }
        let _producer = self.producer_lock();
        let head = self.queue.head.load(Relaxed);
        let tail = self.queue.tail.load(Acquire);
        let used = head.saturating_sub(tail);
        let non_release = commands.iter().any(|command| !command.is_release());
        let reserve = if non_release {
            AUDITION_RELEASE_RESERVE
        } else {
            0
        };
        if used + commands.len() + reserve > AUDITION_QUEUE_CAPACITY {
            return false;
        }
        for (offset, command) in commands.iter().copied().enumerate() {
            unsafe {
                *self.queue.slots[(head + offset) % AUDITION_QUEUE_CAPACITY].get() = command;
            }
        }
        self.queue.head.store(head + commands.len(), Release);
        true
    }

    fn pop_audio_command(&self) -> Option<AuditionCommand> {
        let tail = self.queue.tail.load(Relaxed);
        if tail == self.queue.head.load(Acquire) {
            return None;
        }
        let command = unsafe { *self.queue.slots[tail % AUDITION_QUEUE_CAPACITY].get() };
        self.queue.tail.store(tail + 1, Release);
        Some(command)
    }

    /// Discard pending editor playback while processing is not runnable. This
    /// is deliberately audio-side and allocation-free; already-rendered lanes
    /// are retired by the canonical host-requested reset path.
    pub(crate) fn discard_pending_audio(&self) {
        while self.pop_audio_command().is_some() {}
        unsafe { &mut *self.audio.get() }.pressure = None;
    }

    fn push_note_on(render: &mut RenderState, sample: u32, key: u8, velocity: u8, note_id: i32) {
        push_adapter(
            render,
            AdapterEvent::NoteOn {
                sample,
                channel: 15,
                pitch: key,
                note_id,
                velocity: (f32::from(velocity) / 127.).clamp(0., 1.),
            },
        );
    }

    fn push_note_off(render: &mut RenderState, sample: u32, key: u8, note_id: i32) {
        push_adapter(
            render,
            AdapterEvent::NoteOff {
                sample,
                channel: 15,
                pitch: key,
                note_id,
            },
        );
    }

    pub(crate) fn set_sample_rate(&self, rate: u32) {
        self.sample_rate.store(rate, Release);
    }

    fn compare_frames(&self, milliseconds: u64) -> u64 {
        (u64::from(self.sample_rate.load(Acquire)) * milliseconds / 1000).max(1)
    }

    /// Drain and schedule audition playback for one serialized audio block.
    /// Compare expansion is stateful so one accepted request remains a bounded
    /// soft-then-hard phrase independent of editor lifetime or wall-clock timers.
    pub(crate) fn process_audio(
        &self,
        render: &mut RenderState,
        frames: i32,
        reset_generation: u64,
    ) -> Option<f32> {
        if frames <= 0 {
            return None;
        }
        let frames_u64 = frames as u64;
        let audio = unsafe { &mut *self.audio.get() };
        if audio.reset_generation != reset_generation {
            audio.reset_generation = reset_generation;
            audio.pressure = None;
            if let Some(compare) = audio.compare.take() {
                Self::push_note_off(render, 0, compare.key, compare.note_id);
            }
            while self.pop_audio_command().is_some() {}
        }
        let block_start = audio.clock;
        let block_end = block_start + frames_u64;
        while let Some(command) = self.pop_audio_command() {
            match command {
                AuditionCommand::None => {}
                AuditionCommand::NoteOn {
                    key,
                    velocity,
                    note_id,
                    ..
                } => Self::push_note_on(render, 0, key, velocity, note_id),
                AuditionCommand::NoteOff { key, note_id, .. } => {
                    Self::push_note_off(render, 0, key, note_id)
                }
                AuditionCommand::Compare {
                    key,
                    soft_velocity,
                    hard_velocity,
                    note_id,
                } => {
                    if audio.compare.is_none() {
                        Self::push_note_on(render, 0, key, soft_velocity, note_id);
                        audio.compare = Some(CompareState {
                            key,
                            hard_velocity,
                            note_id,
                            phase: ComparePhase::SoftOff,
                            next_frame: block_start
                                + self.compare_frames(AUDITION_COMPARE_PHASE_MS),
                        });
                    }
                }
                AuditionCommand::Pressure { token, value } => {
                    audio.pressure = Some((token, value.clamp(0., 1.)));
                }
                AuditionCommand::PressureReset { token } => {
                    if audio.pressure.is_some_and(|(active, _)| active == token) {
                        audio.pressure = None;
                    }
                }
            }
        }
        if let Some(mut compare) = audio.compare {
            loop {
                if compare.next_frame >= block_end {
                    audio.compare = Some(compare);
                    break;
                }
                let sample = u32::try_from(compare.next_frame - block_start).unwrap_or(0);
                match compare.phase {
                    ComparePhase::SoftOff => {
                        Self::push_note_off(render, sample, compare.key, compare.note_id);
                        compare.phase = ComparePhase::HardOn;
                        compare.next_frame += self.compare_frames(AUDITION_COMPARE_GAP_MS);
                    }
                    ComparePhase::HardOn => {
                        Self::push_note_on(
                            render,
                            sample,
                            compare.key,
                            compare.hard_velocity,
                            compare.note_id,
                        );
                        compare.phase = ComparePhase::HardOff;
                        compare.next_frame += self.compare_frames(AUDITION_COMPARE_PHASE_MS);
                    }
                    ComparePhase::HardOff => {
                        Self::push_note_off(render, sample, compare.key, compare.note_id);
                        audio.compare = None;
                        break;
                    }
                }
            }
        }
        audio.clock = block_end;
        audio.pressure.map(|(_, value)| value)
    }

    #[cfg(test)]
    pub(crate) fn test_pending_len(&self) -> usize {
        self.queue
            .head
            .load(Acquire)
            .saturating_sub(self.queue.tail.load(Acquire))
    }

    #[cfg(test)]
    pub(crate) fn test_pending_commands(&self) -> Vec<AuditionCommand> {
        let head = self.queue.head.load(Acquire);
        let tail = self.queue.tail.load(Acquire);
        (tail..head)
            .map(|index| unsafe { *self.queue.slots[index % AUDITION_QUEUE_CAPACITY].get() })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn test_compare_active(&self) -> bool {
        unsafe { &*self.audio.get() }.compare.is_some()
    }
}
