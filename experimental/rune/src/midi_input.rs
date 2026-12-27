//! MIDI driver callback -> bounded SPSC -> application drain, adapted from the
//! sequencer lineage for Rune Studio recording. Only the application owns a
//! take. Hardware access is isolated behind `cfg(not(test))`; library tests
//! inject synthetic devices and packets instead of opening driver ports.
//!
//! Lifecycle contract adapted from the pin implementation:
//! - the driver callback never blocks: one bounded ring per device, the final
//!   slot reserved for the first loss, published as an ordered overflow marker
//! - device-relative microsecond timestamps anchor to the monotonic UI clock
//!   with rollover and clock-change recovery, never extrapolating far ahead
//! - each drain processes exactly the prefix present at the cutoff, so events
//!   arriving mid-drain belong to the next interval
//! - channels own independent state: pedal, controllers and sounding keys are
//!   per-channel, and the same key on two channels is two independent gates
//! - the UI projects effective gates to a bounded Forge batch, independently
//!   of capture; the driver never builds monitor events
//! - panic, reset and disconnect end the take as failed and release every
//!   held gate; no stuck notes survive any of them

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rizz_core::time::{PPQ, TICKS_PER_BAR};
use rizz_engine::forge_studio::Event as MonitorEvent;
use rtrb::{Consumer, Producer, RingBuffer};

#[cfg(not(test))]
use midir::{Ignore, MidiInput, MidiInputConnection};

/// One bounded ring capacity in packets. The producer reserves the final
/// slot for the first loss, so a full queue never loses the fact of loss
/// itself: it surfaces as an ordered overflow marker.
pub const CAPACITY: usize = 512;
const MAX_MONITOR_EVENTS: usize = 128;
/// Note ceiling for one take, matching the documented pattern ceiling.
pub const MAX_TAKE_NOTES: usize = 4096;
/// Manual takes fail at this many bars even if never stopped.
pub const MAX_TAKE_BARS: u32 = 16;

/// One recorded gate: positions are ticks inside the take, relative to the
/// arrangement position recording began at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    pub start: u32,
    pub duration: u32,
    pub key: u8,
    pub velocity: u8,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    time: Instant,
    channel: u8,
    key: u8,
    velocity: u8,
}

#[derive(Clone, Copy, Debug)]
enum Packet {
    Key(Event),
    Control(u8, u8, u8, Instant),
    Bend(u8, i16, Instant),
    Pressure(u8, u8, Instant),
    Reset(Instant),
    Overflow(Instant),
}

/// Per-channel controller state. Bend centres on zero; modulation is the
/// last cc1 value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wheels {
    pub bend: i16,
    pub modulation: u8,
}

/// The sole producer side of one device queue. Driver callbacks call
/// [`Writer::receive`]; nothing here may block or allocate.
pub struct Writer {
    tx: Producer<Packet>,
    overflow: Arc<AtomicBool>,
    anchor: Option<(u64, Instant)>,
    last: Option<Instant>,
}

impl Writer {
    pub fn receive(&mut self, micros: u64, data: &[u8], now: Instant) {
        if self.overflow.load(Ordering::Acquire) {
            return;
        }
        let packet = match data {
            [status @ 0x80..=0x9f, k @ 0..=127, v @ 0..=127] => Packet::Key(Event {
                time: self.timestamp(micros, now),
                channel: status & 15,
                key: *k,
                velocity: if *status < 0x90 { 0 } else { *v },
            }),
            [
                status @ 0xb0..=0xbf,
                cc @ (1 | 64 | 120 | 121 | 123..=127),
                v @ 0..=127,
            ] => Packet::Control(status & 15, *cc, *v, self.timestamp(micros, now)),
            // Pressure is monitor-only; leave the take clock anchor alone.
            [status @ 0xd0..=0xdf, value @ 0..=127] => Packet::Pressure(status & 15, *value, now),
            // MIDI 1.0 Tables 1 and 3: bend is LSB first, centred on 0x2000.
            [status @ 0xe0..=0xef, lo @ 0..=127, hi @ 0..=127] => Packet::Bend(
                status & 15,
                i16::from(*hi) * 128 + i16::from(*lo) - 8192,
                self.timestamp(micros, now),
            ),
            [0xff] => Packet::Reset(self.timestamp(micros, now)),
            _ => return,
        };
        // The sole producer reserves the last slot for the first loss.
        // Suspend publishing until the consumer acknowledges the marker.
        let packet = if self.tx.slots() == 1 {
            self.overflow.store(true, Ordering::Release);
            Packet::Overflow(self.last.unwrap_or(now))
        } else {
            packet
        };
        let _ = self.tx.push(packet);
    }

    fn timestamp(&mut self, micros: u64, now: Instant) -> Instant {
        // Anchor device-relative microseconds to the monotonic UI clock.
        // Recover from timestamp rollover and driver clock changes without
        // extrapolating far ahead.
        let time = match self
            .anchor
            .and_then(|(first, t)| t.checked_add(Duration::from_micros(micros.checked_sub(first)?)))
        {
            Some(t)
                if now.saturating_duration_since(t) < Duration::from_millis(250)
                    && t.saturating_duration_since(now) < Duration::from_millis(25)
                    && self.last.is_none_or(|last| t >= last) =>
            {
                t.min(now)
            }
            _ => {
                self.anchor = Some((micros, now));
                now
            }
        };
        self.last = Some(time);
        time
    }
}

/// One connected or injected input device: the consumer half of the ring,
/// the overflow flag shared with its writer and the driver connection hold.
/// Dropping the hold stops the driver stream.
pub struct Device {
    hold: Option<Box<dyn std::any::Any + Send>>,
    rx: Consumer<Packet>,
    // Packets already queued when the UI cancelled monitoring still belong
    // to a recording. Only their monitor projection must be discarded.
    quiet_prefix: usize,
    overflow: Arc<AtomicBool>,
    label: String,
}

impl Device {
    pub fn label(&self) -> &str {
        &self.label
    }
}

fn queue(label: String) -> (Writer, Device) {
    let (tx, rx) = RingBuffer::new(CAPACITY + 1);
    let overflow = Arc::<AtomicBool>::default();
    (
        Writer {
            tx,
            overflow: overflow.clone(),
            anchor: None,
            last: None,
        },
        Device {
            hold: None,
            rx,
            quiet_prefix: 0,
            overflow,
            label,
        },
    )
}

/// One piece of the UI-side recording clock. A delayed driver packet can
/// cross several tempo changes between its timestamp and the next drain.
#[derive(Clone, Copy)]
struct TempoAnchor {
    epoch: Instant,
    ticks: f64,
    bpm: f64,
}

impl TempoAnchor {
    fn position(self, t: Instant) -> f64 {
        self.ticks
            + t.saturating_duration_since(self.epoch).as_secs_f64() * self.bpm / 60. * PPQ as f64
    }
}

struct Take {
    started_at: Instant,
    anchor: TempoAnchor,
    history: VecDeque<TempoAnchor>,
    stop_cutoff: Option<Instant>,
    start_tick: i64,
    held: BTreeMap<(u8, u8), (u64, u8)>,
    notes: Vec<Taken>,
    failed: Option<String>,
}

impl Take {
    fn position(&self, t: Instant) -> f64 {
        if t >= self.anchor.epoch {
            return self.anchor.position(t);
        }
        self.history
            .iter()
            .rev()
            .find(|anchor| anchor.epoch <= t)
            .map_or(0., |anchor| anchor.position(t))
    }

    fn reanchor(&mut self, now: Instant, bpm: f64) {
        if now <= self.anchor.epoch {
            if now == self.anchor.epoch {
                self.anchor.bpm = bpm;
            }
            return;
        }
        let ticks = self.anchor.position(now);
        // No history on the callback. Bound even pathological UI tempo churn;
        // a packet outside retained coverage must not be mapped to tick zero.
        if self.history.len() == 256 {
            self.history.pop_front();
        }
        self.history.push_back(self.anchor);
        self.anchor = TempoAnchor {
            epoch: now,
            ticks,
            bpm,
        };
    }
}

/// Application-side projection. Forge expression is instrument-wide: each
/// source keeps its last writer across batches, independently of note gates.
#[derive(Default)]
struct Monitor {
    events: Vec<(Instant, MonitorEvent)>,
    lost: bool,
    bend_owner: Option<u8>,
    wheel_owner: Option<u8>,
    pressure_owner: Option<u8>,
}

impl Monitor {
    fn push(&mut self, time: Instant, event: MonitorEvent) {
        if self.lost {
            return;
        }
        if self.events.len() == MAX_MONITOR_EVENTS {
            // Never deliver a prefix that might omit a release.
            self.events.clear();
            self.lost = true;
            return;
        }
        self.events.push((time, event));
    }

    fn gate(&mut self, e: Event, was_sounding: bool) {
        let channel = e.channel;
        let pitch = e.key;
        let note_id = 0x20000 + i32::from(channel) * 128 + i32::from(pitch);
        if was_sounding {
            self.push(
                e.time,
                MonitorEvent::NoteOff {
                    sample: 0,
                    channel,
                    pitch,
                    note_id,
                },
            );
        }
        if e.velocity > 0 {
            self.push(
                e.time,
                MonitorEvent::NoteOn {
                    sample: 0,
                    channel,
                    pitch,
                    note_id,
                    velocity: f32::from(e.velocity) / 127.,
                },
            );
        }
    }

    fn reset_controllers(&mut self, channel: u8, time: Instant) {
        if self.bend_owner == Some(channel) {
            self.bend_owner = None;
            self.push(
                time,
                MonitorEvent::Bend {
                    sample: 0,
                    value: 0.,
                },
            );
        }
        if self.wheel_owner == Some(channel) {
            self.wheel_owner = None;
            self.push(
                time,
                MonitorEvent::Wheel {
                    sample: 0,
                    value: 0.,
                },
            );
        }
        if self.pressure_owner == Some(channel) {
            self.pressure_owner = None;
            self.push(
                time,
                MonitorEvent::Pressure {
                    sample: 0,
                    value: 0.,
                },
            );
        }
    }
}

/// The MIDI input service: device lifecycle, per-channel ownership, bounded
/// event semantics and take capture. Everything here is deterministic and
/// test-injectable; only [`Input::scan`] and [`Input::connect`] touch the
/// driver, and both are disabled in unit tests.
pub struct Input {
    device: Option<Device>,
    generation: u64,
    take: Option<Take>,
    monitor: Monitor,
    monitor_resumed: Option<Instant>,
    wheels: [Wheels; 16],
    pedal: [bool; 16],
    /// Raw (channel, key) -> the key is physically down. Releases may be
    /// deferred by the pedal; the gate closes when both agree.
    sounding: BTreeMap<(u8, u8), bool>,
    /// Sticky reason a take ended involuntarily, cleared by the next start.
    take_failure: Option<String>,
    notice: String,
}

impl Default for Input {
    fn default() -> Self {
        Self::new()
    }
}

impl Input {
    pub fn new() -> Self {
        Self {
            device: None,
            generation: 0,
            take: None,
            monitor: Monitor::default(),
            monitor_resumed: None,
            wheels: [Wheels::default(); 16],
            pedal: [false; 16],
            sounding: BTreeMap::new(),
            take_failure: None,
            notice: String::new(),
        }
    }

    pub fn notice(&self) -> &str {
        &self.notice
    }

    pub fn device_label(&self) -> Option<&str> {
        self.device.as_ref().map(|d| d.label.as_str())
    }

    /// Test-injected devices have no driver behind them: the host must skip
    /// port-loss verification for them.
    pub fn injected(&self) -> bool {
        self.device.as_ref().is_some_and(|d| d.hold.is_none())
    }

    pub fn connected(&self) -> bool {
        self.device.is_some()
    }

    /// A port can be replaced between UI polls, even by a same-named port.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn recording(&self) -> bool {
        self.take.is_some()
    }

    /// The sticky reason the last take ended involuntarily (overflow, system
    /// reset, panic or disconnect), cleared by the next `start_take`.
    pub fn take_failure(&self) -> Option<&str> {
        self.take_failure.as_deref()
    }

    /// Live activity readout: sounding gate count, then any pedal down.
    pub fn activity(&self) -> (usize, bool) {
        (self.sounding.len(), self.pedal.iter().any(|pedal| *pedal))
    }

    /// Physical hold, excluding a gate deferred by the sustain pedal.
    pub fn key_down(&self, channel: u8, pitch: u8) -> bool {
        self.sounding.get(&(channel, pitch)) == Some(&true)
    }

    pub fn wheels(&self, channel: u8) -> Wheels {
        self.wheels
            .get(channel as usize)
            .copied()
            .unwrap_or_default()
    }

    /// Consume the complete monitor batch after `poll`. On loss the caller
    /// must cancel audio out of band; a partial batch is never returned.
    pub fn take_monitor_events(&mut self) -> Result<Vec<MonitorEvent>, String> {
        Ok(self
            .take_timed_monitor_events()?
            .into_iter()
            .map(|(_, event)| event)
            .collect())
    }

    /// Consume the same single batch, retaining the driver's monotonic gate
    /// times for recording. Retriggers share one edge and deferred releases
    /// use pedal-up time. Pressure uses callback arrival without altering the
    /// device-time anchor. Do not interpret these as output sample positions.
    pub fn take_timed_monitor_events(&mut self) -> Result<Vec<(Instant, MonitorEvent)>, String> {
        if self.monitor.lost {
            self.clear_monitor_events();
            return Err("MIDI monitor overflow: cancel live audio".into());
        }
        Ok(std::mem::take(&mut self.monitor.events))
    }

    /// Final recording-only snapshot for an explicitly stopped instrument take.
    /// Invoke on the UI thread after silencing output but before discarding the
    /// input queue. The caller must verify monitor ownership and input focus.
    /// Do not send this batch to the voice: a pending tap belongs to history,
    /// not to the next audio callback. The independent MIDI recorder owns its
    /// own stop and must not have its pending input consumed here.
    pub fn take_stop_gates(
        &mut self,
        cutoff: Instant,
    ) -> Result<Vec<(Instant, MonitorEvent)>, String> {
        if self.recording() {
            return Err("Finish the active MIDI recorder first".into());
        }
        if !self.drain() {
            return Err(self.notice.clone());
        }
        let mut events = self.take_timed_monitor_events()?;
        events.retain(|(at, event)| {
            *at <= cutoff
                && matches!(
                    event,
                    MonitorEvent::NoteOn { .. } | MonitorEvent::NoteOff { .. }
                )
        });
        Ok(events)
    }

    /// Discard projected events, expression ownership and pending loss at an
    /// audio cancellation boundary. Never consume packets owed to the take.
    pub fn clear_monitor_events(&mut self) {
        self.monitor = Monitor::default();
    }

    /// Resume after a menu-owned interval, once the old recording-only
    /// snapshot has been consumed. Drop stale control state as well as notes:
    /// filtering projected gates alone cannot undo a pedal-down packet.
    /// Do not fence the queue again: it may already contain a fresh attack.
    pub fn resume_monitor_after_gap(&mut self, resumed: Instant) -> Result<(), String> {
        if self.recording() {
            return Err("Finish the active MIDI recorder first".into());
        }
        let boundary = self
            .monitor_resumed
            .map_or(resumed, |last| last.max(resumed));
        self.release_all();
        self.monitor_resumed = Some(boundary);
        Ok(())
    }

    /// Fence the consumer queue at Stop, monitor arming or focus loss. A
    /// packet submitted after this snapshot can sound on the very next poll.
    pub fn cancel_monitor_input(&mut self) {
        self.clear_monitor_events();
        if let Some(device) = &mut self.device {
            device.quiet_prefix = device.rx.slots();
        }
    }

    /// Enumerate driver ports as (stable OS id, display name). May block
    /// inside the host driver; call on a background thread. Disabled in
    /// unit tests.
    pub fn scan() -> Result<Vec<(String, String)>, String> {
        #[cfg(not(test))]
        {
            let midi = MidiInput::new("RizzDAW input").map_err(|e| e.to_string())?;
            let mut ports = Vec::new();
            for port in midi.ports() {
                if let Ok(name) = midi.port_name(&port) {
                    ports.push((port.id(), name));
                }
            }
            Ok(ports)
        }
        #[cfg(test)]
        {
            Err("Hardware MIDI disabled in unit tests".into())
        }
    }

    /// Connect a driver port by stable OS id. Disabled in unit tests; use
    /// [`Input::inject`] there.
    #[cfg(not(test))]
    pub fn connect(&mut self, id: &str, label: String) -> Result<(), String> {
        let mut midi = MidiInput::new("RizzDAW input").map_err(|e| e.to_string())?;
        // Ignore SysEx, timing and active sensing before application dispatch.
        midi.ignore(Ignore::All);
        let port = midi
            .find_port_by_id(id)
            .ok_or("MIDI device unavailable; scan again")?;
        let (writer, mut device) = queue(label);
        let connection: MidiInputConnection<Writer> = midi
            .connect(
                &port,
                "RizzDAW notes",
                |t, data, w| w.receive(t, data, Instant::now()),
                writer,
            )
            .map_err(|e| e.to_string())?;
        device.hold = Some(Box::new(connection));
        self.fail_take("MIDI input replaced");
        self.generation = self.generation.wrapping_add(1);
        self.release_all();
        self.device = Some(device);
        self.notice.clear();
        Ok(())
    }

    #[cfg(test)]
    pub fn connect(&mut self, _id: &str, _label: String) -> Result<(), String> {
        Err("Hardware MIDI disabled in unit tests".into())
    }

    /// Test injection: install a synthetic device and return its writer, so
    /// tests drive packets through the exact driver-callback path.
    pub fn inject(&mut self, label: &str) -> Writer {
        let (writer, device) = queue(label.to_owned());
        self.fail_take("MIDI input replaced");
        self.generation = self.generation.wrapping_add(1);
        self.release_all();
        self.device = Some(device);
        self.notice.clear();
        writer
    }

    /// User disconnect, reselection replacement or verified loss: every held
    /// gate releases and an in-flight take fails rather than completing half
    /// captured.
    pub fn disconnect(&mut self, why: &str) {
        self.device = None;
        self.fail_take(why);
        self.release_all();
        if !why.is_empty() {
            self.notice = why.into();
        }
    }

    /// Panic: end the take as failed and release every gate regardless of
    /// pedal state. The device stays connected; only musical state resets.
    pub fn panic(&mut self, why: &str) {
        self.fail_take(why);
        // Consume the pre-panic prefix so it cannot retrigger on the next poll.
        self.drain();
        self.release_all();
        self.notice = why.into();
    }

    fn fail_take(&mut self, why: &str) {
        if self.take.take().is_some() && !why.is_empty() {
            self.take_failure = Some(why.into());
        }
    }

    fn release_all(&mut self) {
        self.clear_monitor_events();
        self.monitor_resumed = None;
        self.sounding.clear();
        self.pedal.fill(false);
        self.wheels.fill(Wheels::default());
    }

    /// Begin capturing at arrangement `start_tick` under `bpm`. One take at a
    /// time; the clock is the monotonic UI clock, so the capture stays correct
    /// with the transport stopped.
    pub fn start_take(&mut self, now: Instant, bpm: f64, start_tick: i64) -> Result<(), String> {
        if self.take.is_some() {
            return Err("Finish the current take first".into());
        }
        if !(20.0..=999.0).contains(&bpm) {
            return Err("Invalid tempo".into());
        }
        if start_tick < 0 {
            return Err("Invalid take position".into());
        }
        self.drain();
        self.clear_monitor_events();
        self.take_failure = None;
        self.take = Some(Take {
            started_at: now,
            anchor: TempoAnchor {
                epoch: now,
                ticks: 0.,
                bpm,
            },
            history: VecDeque::new(),
            stop_cutoff: None,
            start_tick,
            held: BTreeMap::new(),
            notes: Vec::new(),
            failed: None,
        });
        self.notice.clear();
        Ok(())
    }

    /// End the take, closing every still-held gate at the stop position.
    /// Returns the arrangement start tick and the captured notes, or the
    /// failure reason when overflow, reset, panic or disconnect broke it.
    pub fn stop_take(&mut self, now: Instant) -> Result<(i64, Vec<Taken>), String> {
        // The producer may append a packet after Stop was timestamped but
        // before drain snapshots the queue. Keep processing device state and
        // loss notifications, but close the take at the requested instant.
        if let Some(take) = &mut self.take {
            take.stop_cutoff = Some(now);
        }
        self.drain();
        self.clear_monitor_events();
        let Some(mut take) = self.take.take() else {
            if let Some(reason) = self.take_failure.take() {
                return Err(reason);
            }
            return Err("No take in progress".into());
        };
        let off = take.position(now).round() as u64;
        let held: Vec<(u64, u8, u8)> = take
            .held
            .iter()
            .map(|(&(_, key), &(on, velocity))| (on, velocity, key))
            .collect();
        for (on, velocity, key) in held {
            Self::gate(&mut take, key, velocity, on, off);
        }
        if let Some(reason) = take.failed.take() {
            return Err(reason);
        }
        if take.notes.is_empty() {
            return Err("No notes played".into());
        }
        Ok((take.start_tick, take.notes))
    }

    /// Discard the in-flight take without committing anything.
    pub fn cancel_take(&mut self) {
        self.take = None;
        self.drain();
        self.release_all();
    }

    /// The take span so far: arrangement start tick and current position in
    /// take ticks, for progress readouts.
    pub fn take_position(&self, now: Instant) -> Option<(i64, f64)> {
        self.take.as_ref().map(|t| (t.start_tick, t.position(now)))
    }

    /// Drain at most one queue capacity per update and advance take bounds.
    /// `bpm` re-anchors the tick mapping when the project tempo changes
    /// mid-take. Returns false when overflow or reset broke the capture.
    pub fn poll(&mut self, now: Instant, bpm: f64) -> bool {
        let ok = self.drain();
        if let Some(take) = &mut self.take {
            if take.anchor.bpm != bpm && (20.0..=999.0).contains(&bpm) {
                take.reanchor(now, bpm);
            }
            let end = f64::from(MAX_TAKE_BARS * TICKS_PER_BAR as u32);
            if take.position(now) >= end {
                take.failed = Some(format!("Take reached {MAX_TAKE_BARS} bars"));
                if let Some(reason) = take.failed.clone() {
                    self.take_failure = Some(reason);
                }
                self.take = None;
                self.release_all();
            }
        }
        ok
    }

    // slots() acquires the consumer head once. Process that exact prefix;
    // later arrivals belong to the next interval.
    fn drain(&mut self) -> bool {
        let Some(mut device) = self.device.take() else {
            return true;
        };
        let mut ok = true;
        for _ in 0..device.rx.slots() {
            let Ok(packet) = device.rx.pop() else {
                break;
            };
            match packet {
                Packet::Overflow(_t) => {
                    let why = if self.recording() {
                        "MIDI overflow: incomplete take stopped"
                    } else {
                        "MIDI overflow: input lost"
                    };
                    self.reset(why);
                    self.monitor.lost = true;
                    device.overflow.store(false, Ordering::Release);
                    ok = false;
                }
                _ if !ok => (),
                Packet::Reset(_t) => {
                    self.reset("MIDI system reset");
                    ok = false;
                }
                // Only a monitor-only gap may reject packets. Physical loss
                // and reset markers above remain authoritative at all times.
                Packet::Key(Event { time, .. })
                | Packet::Control(_, _, _, time)
                | Packet::Bend(_, _, time)
                | Packet::Pressure(_, _, time)
                    if self.take.is_none() && self.monitor_resumed.is_some_and(|t| time < t) =>
                {
                    ()
                }
                Packet::Control(ch, cc, value, time) => self.control(ch, cc, value, time),
                Packet::Bend(ch, bend, time) => {
                    self.wheels[ch as usize].bend = bend;
                    self.monitor.bend_owner = Some(ch);
                    self.monitor.push(
                        time,
                        MonitorEvent::Bend {
                            sample: 0,
                            value: f32::from(bend) / 8192.,
                        },
                    );
                }
                Packet::Pressure(ch, value, time) => {
                    self.monitor.pressure_owner = Some(ch);
                    self.monitor.push(
                        time,
                        MonitorEvent::Pressure {
                            sample: 0,
                            value: f32::from(value) / 127.,
                        },
                    );
                }
                Packet::Key(event) => self.event(event, false),
            }
            if device.quiet_prefix != 0 {
                device.quiet_prefix -= 1;
                if device.quiet_prefix == 0 && ok {
                    self.clear_monitor_events();
                }
            }
        }
        self.device = Some(device);
        ok
    }

    fn control(&mut self, channel: u8, cc: u8, value: u8, time: Instant) {
        let i = channel as usize;
        match cc {
            1 => {
                self.wheels[i].modulation = value;
                self.monitor.wheel_owner = Some(channel);
                self.monitor.push(
                    time,
                    MonitorEvent::Wheel {
                        sample: 0,
                        value: f32::from(value) / 127.,
                    },
                );
                return;
            }
            121 => {
                self.wheels[i] = Wheels::default();
                self.pedal[i] = false;
                self.monitor.reset_controllers(channel, time);
            }
            64 => {
                self.pedal[i] = value >= 64;
                if self.pedal[i] {
                    return;
                }
            }
            _ => (),
        }
        // Pedal lift and CC121 close only deferred gates. Channel modes
        // release every key, but only CC120 bypasses a depressed pedal.
        let all = !matches!(cc, 64 | 121);
        let keys: Vec<_> = self
            .sounding
            .range((channel, 0)..=(channel, 127))
            .filter_map(|(&(_, key), &down)| (!down || all).then_some(key))
            .collect();
        for key in keys {
            self.event(
                Event {
                    channel,
                    key,
                    velocity: 0,
                    time,
                },
                cc == 120,
            );
        }
    }

    fn event(&mut self, e: Event, force_off: bool) {
        let id = (e.channel, e.key);
        if e.velocity == 0
            && !force_off
            && self.pedal[e.channel as usize]
            && let Some(down) = self.sounding.get_mut(&id)
        {
            // Pedal holds the gate open; the release lands when it lifts.
            *down = false;
            return;
        }
        let previous = if e.velocity == 0 {
            self.sounding.remove(&id)
        } else {
            self.sounding.insert(id, true)
        };
        self.monitor.gate(e, previous.is_some());
        let Some(take) = &mut self.take else {
            return;
        };
        // Driver-relative timestamps may predate Record even when the packet
        // is received after it. Preserve live device state above, but never
        // fold a pre-roll attack into tick zero of this take.
        if e.time < take.started_at || take.stop_cutoff.is_some_and(|cutoff| e.time > cutoff) {
            return;
        }
        if take
            .history
            .front()
            .is_some_and(|anchor| e.time < anchor.epoch)
        {
            take.failed
                .get_or_insert_with(|| "MIDI event predates retained tempo history".into());
            return;
        }
        let tick = take.position(e.time).round() as u64;
        let previous = take.held.remove(&id);
        if e.velocity > 0 {
            take.held.insert(id, (tick, e.velocity));
        }
        if let Some((on, velocity)) = previous {
            Self::gate(take, e.key, velocity, on, tick);
        }
    }

    fn gate(take: &mut Take, key: u8, velocity: u8, on: u64, off: u64) {
        let end = u64::from(MAX_TAKE_BARS * TICKS_PER_BAR as u32);
        if on >= end {
            return;
        }
        if take.notes.len() >= MAX_TAKE_NOTES {
            if take.failed.is_none() {
                take.failed = Some(format!("MIDI take full ({MAX_TAKE_NOTES} notes)"));
            }
            return;
        }
        let duration = off.min(end).saturating_sub(on).max(1) as u32;
        take.notes.push(Taken {
            start: on as u32,
            duration,
            key,
            velocity,
        });
    }

    fn reset(&mut self, why: &str) {
        self.fail_take(why);
        self.release_all();
        self.notice = why.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(micros: u64, msg: &[u8], w: &mut Writer, epoch: Instant, at: u64) {
        w.receive(micros * 1000, msg, epoch + Duration::from_millis(at));
    }

    fn started() -> (Input, Writer, Instant) {
        let mut input = Input::new();
        let writer = input.inject("test rig");
        let now = Instant::now();
        input.start_take(now, 120., 0).unwrap();
        (input, writer, now)
    }

    #[test]
    fn delayed_drain_keeps_device_spacing_reattack_and_pedal_edges() {
        let (mut input, mut writer, epoch) = started();
        // The driver delivers a delayed burst with distinct source timestamps.
        ms(1000, &[0x90, 60, 99], &mut writer, epoch, 0);
        for (at, msg) in [
            (1010, [0xb0, 64, 127]),
            (1020, [0x80, 60, 0]),
            (1040, [0x90, 60, 70]),
            (1050, [0x80, 60, 0]),
            (1080, [0xb0, 64, 0]),
        ] {
            ms(at, &msg, &mut writer, epoch, 100);
        }
        assert!(input.poll(epoch + Duration::from_millis(190), 120.));
        let events = input.take_timed_monitor_events().unwrap();
        let edges: Vec<_> = events
            .iter()
            .map(|(when, event)| {
                (
                    when.duration_since(epoch).as_millis(),
                    matches!(event, MonitorEvent::NoteOn { .. }),
                )
            })
            .collect();
        assert_eq!(edges, [(0, true), (40, false), (40, true), (80, false)]);
        assert!(input.take_monitor_events().unwrap().is_empty());
    }

    #[test]
    fn delayed_pre_record_attack_cannot_enter_the_first_tick() {
        let mut input = Input::new();
        let mut writer = input.inject("driver");
        let epoch = Instant::now();
        // Establish the device clock before recording. The callback then
        // delivers last session's tap after the Record gesture.
        ms(0, &[0xb0, 1, 0], &mut writer, epoch, 0);
        input
            .start_take(epoch + Duration::from_millis(150), 120., 15360)
            .unwrap();
        ms(125, &[0x90, 60, 70], &mut writer, epoch, 175);
        ms(145, &[0x80, 60, 0], &mut writer, epoch, 180);
        ms(150, &[0x90, 60, 91], &mut writer, epoch, 185);
        ms(275, &[0x80, 60, 0], &mut writer, epoch, 330);
        let (start, notes) = input.stop_take(epoch + Duration::from_millis(400)).unwrap();
        let observed: Vec<_> = notes
            .iter()
            .map(|n| (n.start, n.duration, n.velocity))
            .collect();
        assert_eq!(start, 15360);
        assert_eq!(observed, [(0, 240, 91)]);
    }

    #[test]
    fn delayed_pre_record_key_remains_monitor_only_across_a_tempo_change() {
        let mut input = Input::new();
        let mut writer = input.inject("driver");
        let epoch = Instant::now();
        ms(0, &[0xb0, 1, 0], &mut writer, epoch, 0);
        input
            .start_take(epoch + Duration::from_millis(100), 120., 0)
            .unwrap();
        ms(75, &[0x90, 60, 60], &mut writer, epoch, 125);
        ms(150, &[0x90, 64, 80], &mut writer, epoch, 175);
        assert!(input.poll(epoch + Duration::from_millis(200), 240.));
        let projected = input.take_timed_monitor_events().unwrap();
        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].0, epoch + Duration::from_millis(75));
        ms(250, &[0x80, 60, 0], &mut writer, epoch, 250);
        ms(300, &[0x80, 64, 0], &mut writer, epoch, 300);
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(350)).unwrap();
        // 50 ms into the take = 96 ticks. Duration is 50 ms at 120 BPM
        // followed by 100 ms at 240 BPM, or 96 + 384 ticks.
        assert_eq!(notes.len(), 1);
        assert_eq!(
            (notes[0].key, notes[0].start, notes[0].duration),
            (64, 96, 480)
        );
        assert_eq!(input.activity().0, 0);
    }

    #[test]
    fn recorder_stop_cut_does_not_extend_a_release_or_add_a_future_attack() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 95], &mut writer, epoch, 0);
        ms(125, &[0x91, 64, 83], &mut writer, epoch, 125);
        ms(250, &[0x81, 64, 0], &mut writer, epoch, 250);
        let cutoff = epoch + Duration::from_millis(250);
        // A callback can enqueue packets between the Stop gesture timestamp
        // and the application's acquisition of the consumer prefix.
        ms(300, &[0x80, 60, 0], &mut writer, epoch, 300);
        ms(310, &[0x90, 67, 107], &mut writer, epoch, 310);
        let (at, notes) = input.stop_take(cutoff).unwrap();
        assert_eq!(at, 0);
        let mut geometry: Vec<_> = notes.iter().map(|n| (n.key, n.start, n.duration)).collect();
        geometry.sort_unstable();
        assert_eq!(geometry, [(60, 0, 480), (64, 240, 240)]);
        assert!(!input.recording());
        assert!(input.take_monitor_events().unwrap().is_empty());
    }

    #[test]
    fn recorder_stop_fences_deferred_pedal_release_but_still_reports_loss() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 70], &mut writer, epoch, 0);
        ms(20, &[0xb0, 64, 127], &mut writer, epoch, 20);
        ms(90, &[0x80, 60, 0], &mut writer, epoch, 90);
        ms(500, &[0xb0, 64, 0], &mut writer, epoch, 500);
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(250)).unwrap();
        assert_eq!((notes.len(), notes[0].duration), (1, 480));
        assert_eq!(input.activity().0, 0, "device state still sees pedal lift");

        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 70], &mut writer, epoch, 0);
        ms(300, &[0xff], &mut writer, epoch, 300);
        let error = input
            .stop_take(epoch + Duration::from_millis(250))
            .unwrap_err();
        assert!(error.contains("reset"), "{error}");
    }

    #[test]
    fn stop_snapshot_keeps_a_queued_tap_once_and_excludes_later_input() {
        let mut input = Input::new();
        let mut writer = input.inject("stop snapshot");
        let epoch = Instant::now();
        ms(125, &[0x90, 60, 85], &mut writer, epoch, 125);
        ms(150, &[0xb0, 64, 127], &mut writer, epoch, 150);
        ms(180, &[0x80, 60, 0], &mut writer, epoch, 180);
        ms(220, &[0xd0, 64], &mut writer, epoch, 220);
        ms(250, &[0xb0, 64, 0], &mut writer, epoch, 250);
        ms(251, &[0x90, 70, 81], &mut writer, epoch, 251);
        let cutoff = epoch + Duration::from_millis(250);
        let batch = input.take_stop_gates(cutoff).unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].0, epoch + Duration::from_millis(125));
        assert_eq!(batch[1].0, cutoff);
        assert!(matches!(batch[0].1, MonitorEvent::NoteOn { pitch: 60, .. }));
        assert!(matches!(
            batch[1].1,
            MonitorEvent::NoteOff { pitch: 60, .. }
        ));
        assert!(input.take_stop_gates(cutoff).unwrap().is_empty());
        assert!(input.take_monitor_events().unwrap().is_empty());
    }

    #[test]
    fn stop_snapshot_refuses_other_recorder_and_never_returns_overflow_prefix() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 100], &mut writer, epoch, 0);
        let stop = epoch + Duration::from_millis(250);
        assert!(input.take_stop_gates(stop).is_err());
        let (_, notes) = input.stop_take(stop).unwrap();
        assert_eq!((notes.len(), notes[0].duration), (1, 480));
        let mut writer = input.inject("overflow");
        for pitch in 0..128 {
            writer.receive(0, &[0x90, pitch, 85], epoch);
        }
        writer.receive(0, &[0xb0, 123, 0], epoch);
        assert!(
            input
                .take_stop_gates(stop)
                .unwrap_err()
                .contains("overflow")
        );
        assert!(input.take_monitor_events().unwrap().is_empty());
    }

    #[test]
    fn timed_monitor_cancellation_drops_the_old_prefix_and_its_timestamps() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 99], &mut writer, epoch, 0);
        input.cancel_monitor_input();
        ms(12, &[0x91, 64, 80], &mut writer, epoch, 12);
        assert!(input.poll(epoch + Duration::from_millis(60), 120.));
        let events = input.take_timed_monitor_events().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, epoch + Duration::from_millis(12));
        assert!(matches!(
            events[0].1,
            MonitorEvent::NoteOn {
                pitch: 64,
                channel: 1,
                ..
            }
        ));
        assert!(input.take_timed_monitor_events().unwrap().is_empty());
    }

    #[test]
    fn monitor_and_take_share_pedal_reattack_and_mixed_channel_gates() {
        let (mut input, mut writer, epoch) = started();
        for (at, bytes) in [
            (0, [0x90, 60, 85]),
            (0, [0xb0, 64, 127]),
            (125, [0x9f, 60, 127]),
            (250, [0x80, 60, 42]),
            (375, [0x90, 60, 90]),
            (500, [0x9f, 60, 0]),
            (500, [0x80, 60, 0]),
        ] {
            ms(at, &bytes, &mut writer, epoch, at);
        }
        input.poll(epoch + Duration::from_millis(500), 120.);
        let attack = |channel, note_id, velocity| MonitorEvent::NoteOn {
            sample: 0,
            channel,
            pitch: 60,
            note_id,
            velocity,
        };
        let release = |channel, note_id| MonitorEvent::NoteOff {
            sample: 0,
            channel,
            pitch: 60,
            note_id,
        };
        assert_eq!(
            input.take_monitor_events().unwrap(),
            [
                attack(0, 0x2003c, 85. / 127.),
                attack(15, 0x207bc, 1.),
                release(0, 0x2003c),
                attack(0, 0x2003c, 90. / 127.),
                release(15, 0x207bc),
            ]
        );
        ms(625, &[0xb0, 64, 0], &mut writer, epoch, 625);
        let now = epoch + Duration::from_millis(625);
        input.poll(now, 120.);
        assert_eq!(input.take_monitor_events().unwrap(), [release(0, 0x2003c)]);
        assert!(input.take_monitor_events().unwrap().is_empty());
        let (_, notes) = input.stop_take(now).unwrap();
        let note = |start, duration, velocity| Taken {
            start,
            duration,
            key: 60,
            velocity,
        };
        assert_eq!(
            notes,
            [note(0, 720, 85), note(240, 720, 127), note(720, 480, 90)]
        );
    }

    #[test]
    fn monitor_pressure_bend_and_wheel_reset_only_their_last_writer() {
        let mut input = Input::new();
        let mut writer = input.inject("rig");
        let now = Instant::now();
        writer.receive(0, &[0xd0, 128], now);
        writer.receive(0, &[0xdf, 64, 0], now);
        writer.receive(0, &[0xd0, 127], now);
        writer.receive(0, &[0xdf, 64], now);
        writer.receive(0, &[0xe0, 0, 0], now);
        writer.receive(0, &[0xe0, 1, 96], now);
        writer.receive(0, &[0xb1, 1, 99], now);
        input.poll(now, 120.);
        let pressure = |value| MonitorEvent::Pressure { sample: 0, value };
        let bend = |value| MonitorEvent::Bend { sample: 0, value };
        let wheel = |value| MonitorEvent::Wheel { sample: 0, value };
        assert_eq!(
            input.take_monitor_events().unwrap(),
            [
                pressure(1.),
                pressure(64. / 127.),
                bend(-1.),
                bend(4097. / 8192.),
                wheel(99. / 127.),
            ]
        );
        writer.receive(0, &[0xb0, 121, 0], now);
        writer.receive(0, &[0xb0, 121, 0], now);
        input.poll(now, 120.);
        assert_eq!(input.take_monitor_events().unwrap(), [bend(0.)]);
        writer.receive(0, &[0xbf, 121, 0], now);
        writer.receive(0, &[0xb1, 121, 0], now);
        input.poll(now, 120.);
        assert_eq!(
            input.take_monitor_events().unwrap(),
            [pressure(0.), wheel(0.)]
        );
    }

    #[test]
    fn monitor_channel_modes_respect_pedal_except_all_sound_off() {
        let (mut input, mut writer, now) = started();
        for ch in 0..3 {
            writer.receive(0, &[0xb0 | ch, 64, 127], now);
            writer.receive(0, &[0x90 | ch, 60, 99], now);
        }
        input.poll(now, 120.);
        assert_eq!(input.take_monitor_events().unwrap().len(), 3);
        writer.receive(0, &[0xb0, 123, 0], now);
        writer.receive(0, &[0xb1, 120, 0], now);
        writer.receive(0, &[0xb2, 121, 0], now); // Physical key still down.
        input.poll(now, 120.);
        let off = |channel, note_id| MonitorEvent::NoteOff {
            sample: 0,
            channel,
            pitch: 60,
            note_id,
        };
        assert_eq!(input.take_monitor_events().unwrap(), [off(1, 0x200bc)]);
        writer.receive(0, &[0xb2, 123, 0], now);
        writer.receive(0, &[0xb0, 121, 0], now);
        writer.receive(0, &[0x81, 60, 0], now); // No duplicate off after CC120.
        input.poll(now, 120.);
        assert_eq!(
            input.take_monitor_events().unwrap(),
            [off(2, 0x2013c), off(0, 0x2003c)]
        );
    }

    #[test]
    fn monitor_release_overflow_rejects_entire_batch_but_preserves_take() {
        let (mut input, mut writer, now) = started();
        for pitch in 0..128 {
            writer.receive(0, &[0x90, pitch, 100], now);
        }
        assert!(input.poll(now, 120.));
        assert_eq!(input.take_monitor_events().unwrap().len(), 128);
        // Two packets expand to 129 events. The last release must not be lost silently.
        writer.receive(0, &[0xd0, 55], now);
        writer.receive(0, &[0xb0, 123, 0], now);
        assert!(input.poll(now, 120.));
        writer.receive(0, &[0xd0, 56], now);
        input.poll(now, 120.);
        assert!(
            input
                .take_monitor_events()
                .unwrap_err()
                .contains("overflow")
        );
        assert!(input.take_monitor_events().unwrap().is_empty());
        assert_eq!(input.activity().0, 0);
        writer.receive(0, &[0xd0, 127], now);
        input.poll(now, 120.);
        assert_eq!(
            input.take_monitor_events().unwrap(),
            [MonitorEvent::Pressure {
                sample: 0,
                value: 1.
            }]
        );
        assert_eq!(input.stop_take(now).unwrap().1.len(), 128);
    }

    #[test]
    fn monitor_fence_preserves_take_and_first_new_packet() {
        let (mut input, mut writer, now) = started();
        writer.receive(0, &[0x90, 60, 85], now);
        writer.receive(0, &[0xe0, 0, 96], now);
        input.cancel_monitor_input();
        writer.receive(0, &[0xb0, 121, 0], now);
        writer.receive(0, &[0x90, 62, 95], now);
        let end = now + Duration::from_millis(250);
        assert!(input.poll(end, 120.));
        assert!(matches!(
            input.take_monitor_events().unwrap().as_slice(),
            [MonitorEvent::NoteOn { pitch: 62, .. }]
        ));
        let notes = input.stop_take(end).unwrap().1;
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn monitor_clear_and_lifecycle_boundaries_discard_stale_batches() {
        let mut input = Input::new();
        let mut writer = input.inject("rig");
        let now = Instant::now();
        for _ in 0..129 {
            writer.receive(0, &[0xd0, 44], now);
        }
        input.poll(now, 120.);
        input.clear_monitor_events();
        writer.receive(0, &[0xb0, 121, 0], now);
        input.poll(now, 120.);
        assert!(input.take_monitor_events().unwrap().is_empty());

        writer.receive(0, &[0x90, 60, 85], now);
        input.start_take(now, 120., 0).unwrap();
        assert!(input.take_monitor_events().unwrap().is_empty());
        writer.receive(0, &[0x90, 62, 85], now);
        assert_eq!(input.stop_take(now).unwrap().1.len(), 1);
        assert!(input.take_monitor_events().unwrap().is_empty());
        writer.receive(0, &[0x90, 63, 85], now);
        input.poll(now, 120.);
        writer.receive(0, &[0x90, 64, 85], now);
        input.panic("panic");
        input.poll(now, 120.);
        assert!(input.take_monitor_events().unwrap().is_empty());
        writer.receive(0, &[0x90, 65, 85], now);
        input.poll(now, 120.);
        input.disconnect("lost");
        assert!(input.take_monitor_events().unwrap().is_empty());
    }

    #[test]
    fn pedal_defers_release_per_channel_and_lift_closes_only_deferred_gates() {
        let (mut input, mut writer, epoch) = started();
        // Channel 0: pedal down, key attack, physical release beneath the pedal.
        ms(0, &[0xb0, 64, 127], &mut writer, epoch, 0);
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        ms(125, &[0x80, 60, 0], &mut writer, epoch, 125);
        // Channel 1: same key number, no pedal — independent ownership.
        ms(0, &[0x91, 60, 77], &mut writer, epoch, 0);
        ms(125, &[0x81, 60, 0], &mut writer, epoch, 125);
        input.poll(epoch + Duration::from_millis(200), 120.);
        assert_eq!(
            input.activity().0,
            1,
            "only the pedal-deferred gate still sounds; channel 1 closed cleanly"
        );
        // Pedal lift on channel 0 closes its deferred gate.
        ms(200, &[0xb0, 64, 0], &mut writer, epoch, 200);
        input.poll(epoch + Duration::from_millis(210), 120.);
        assert_eq!(input.activity().0, 0, "the deferred gate releases on lift");
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(400)).unwrap();
        let ch0 = notes.iter().find(|n| n.velocity == 85).unwrap();
        let ch1 = notes.iter().find(|n| n.velocity == 77).unwrap();
        assert!(
            ch0.duration > ch1.duration,
            "pedal extended the deferred gate: {ch0:?} vs {ch1:?}"
        );
    }

    #[test]
    fn cc121_resets_only_its_channel_and_cc120_closes_under_pedal() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0xb0, 64, 127], &mut writer, epoch, 0);
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        ms(50, &[0x80, 60, 0], &mut writer, epoch, 50);
        ms(0, &[0xb1, 64, 127], &mut writer, epoch, 0);
        ms(0, &[0x91, 64, 90], &mut writer, epoch, 0);
        ms(50, &[0x81, 64, 0], &mut writer, epoch, 50);
        input.poll(epoch + Duration::from_millis(100), 120.);
        assert_eq!(input.activity().0, 2);
        // cc121 on channel 0: pedal resets, deferred gate releases.
        ms(100, &[0xb0, 121, 0], &mut writer, epoch, 100);
        input.poll(epoch + Duration::from_millis(110), 120.);
        assert_eq!(input.activity().0, 1, "channel 1 pedal survives cc121 on 0");
        ms(0, &[0xb1, 1, 99], &mut writer, epoch, 0);
        input.poll(epoch + Duration::from_millis(115), 120.);
        assert_eq!(
            input.wheels(1).modulation,
            99,
            "cc1 survives cc121 on another channel"
        );
        assert_eq!(
            input.wheels(0).modulation,
            0,
            "cc121 cleared its own modulation"
        );
        // cc120 all-sound-off on channel 1 closes even beneath the pedal.
        ms(120, &[0xb1, 120, 0], &mut writer, epoch, 120);
        input.poll(epoch + Duration::from_millis(130), 120.);
        assert_eq!(input.activity().0, 0);
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(400)).unwrap();
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn reattack_closes_the_prior_gate_at_the_new_attack() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        ms(250, &[0x90, 60, 90], &mut writer, epoch, 250);
        ms(500, &[0x80, 60, 0], &mut writer, epoch, 500);
        input.poll(epoch + Duration::from_millis(510), 120.);
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(600)).unwrap();
        assert_eq!(notes.len(), 2, "two independent gates: {notes:?}");
        // 120 bpm: one beat is 500ms = 960 ticks; the 250ms reattack lands
        // halfway through the first beat.
        assert_eq!(notes[0].start, 0);
        assert_eq!(notes[0].duration, 480, "first gate closes at reattack");
        assert_eq!(notes[1].start, 480);
    }

    #[test]
    fn overflow_fails_the_take_and_releases_everything() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        // Flood past capacity: the final slot becomes the ordered loss marker.
        for i in 0..(CAPACITY + 8) {
            let key = 30 + (i % 60) as u8;
            ms(0, &[0x90, key, 60], &mut writer, epoch, 0);
        }
        input.poll(epoch + Duration::from_millis(10), 120.);
        assert!(
            input
                .take_monitor_events()
                .unwrap_err()
                .contains("overflow")
        );
        assert!(!input.recording(), "overflow ends the take");
        assert_eq!(input.activity().0, 0, "no gates survive overflow");
        assert!(
            input.take_failure().is_some_and(|r| r.contains("overflow")),
            "sticky overflow reason: {:?}",
            input.take_failure()
        );
        let err = input
            .stop_take(epoch + Duration::from_millis(20))
            .unwrap_err();
        assert!(err.contains("overflow"), "{err}");
    }

    #[test]
    fn system_reset_fails_the_take() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        ms(10, &[0xff], &mut writer, epoch, 10);
        ms(15, &[0x91, 61, 90], &mut writer, epoch, 15);
        assert!(!input.poll(epoch + Duration::from_millis(20), 120.));
        assert!(input.take_monitor_events().unwrap().is_empty());
        assert!(!input.recording());
        assert_eq!(input.take_failure(), Some("MIDI system reset"));
    }

    #[test]
    fn panic_and_disconnect_fail_the_take_with_their_reasons() {
        // Panic keeps the device connected but kills the take.
        let (mut input, _writer, _epoch) = started();
        input.panic("All keys released");
        assert!(!input.recording() && input.connected());
        assert_eq!(input.take_failure(), Some("All keys released"));
        // Disconnect drops the device and fails the same way.
        let (mut input, _writer, _epoch) = started();
        input.disconnect("MIDI input lost");
        assert!(!input.recording() && !input.connected());
        assert_eq!(input.take_failure(), Some("MIDI input lost"));
        // The next take starts clean.
        let now = Instant::now();
        input.start_take(now, 120., 0).unwrap();
        assert!(input.take_failure().is_none());
    }

    #[test]
    fn delayed_packet_uses_the_tempo_at_each_edge_not_the_last_poll() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0xb0, 1, 0], &mut writer, epoch, 0);
        assert!(input.poll(epoch + Duration::from_millis(100), 60.));
        assert!(input.poll(epoch + Duration::from_millis(200), 240.));
        // Two tempo changes have reached the UI by the time these delayed
        // packets arrive. All timestamps remain inside the driver clock window.
        ms(50, &[0x90, 60, 85], &mut writer, epoch, 225);
        ms(150, &[0x80, 60, 0], &mut writer, epoch, 225);
        ms(150, &[0x91, 64, 91], &mut writer, epoch, 225);
        ms(250, &[0x81, 64, 0], &mut writer, epoch, 275);
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(300)).unwrap();
        // 100 ms each at 120 and 60 BPM produces 192 + 96 ticks, then
        // 50 ms at 240 BPM adds another 192 ticks.
        let geometry: Vec<_> = notes.iter().map(|n| (n.key, n.start, n.duration)).collect();
        assert_eq!(geometry, [(60, 96, 144), (64, 240, 240)]);
    }

    #[test]
    fn menu_pedal_cannot_own_a_fresh_release_even_if_delivered_late() {
        for delayed in [false, true] {
            let mut input = Input::new();
            let mut writer = input.inject("menu clock");
            let t = Instant::now();
            ms(0, &[0x90, 60, 75], &mut writer, t, 0);
            ms(50, &[0x80, 60, 0], &mut writer, t, 50);
            if !delayed {
                ms(125, &[0xb0, 64, 127], &mut writer, t, 125);
            }
            assert_eq!(
                input
                    .take_stop_gates(t + Duration::from_millis(100))
                    .unwrap()
                    .len(),
                2
            );
            if delayed {
                ms(125, &[0xb0, 64, 127], &mut writer, t, 175);
            }
            ms(175, &[0x90, 65, 93], &mut writer, t, 175);
            input
                .resume_monitor_after_gap(t + Duration::from_millis(150))
                .unwrap();
            ms(225, &[0x80, 65, 0], &mut writer, t, 225);
            assert!(input.poll(t + Duration::from_millis(250), 120.));
            let batch = input.take_timed_monitor_events().unwrap();
            assert_eq!(batch.len(), 2);
            assert!(matches!(batch[0].1, MonitorEvent::NoteOn { pitch: 65, .. }));
            assert!(matches!(
                batch[1].1,
                MonitorEvent::NoteOff { pitch: 65, .. }
            ));
            assert_eq!(batch[1].0, t + Duration::from_millis(225));
            assert_eq!(input.activity().0, 0);
        }
    }

    #[test]
    fn resume_gap_preserves_recorder_ownership_and_new_pedal_intent() {
        let (mut input, mut writer, t) = started();
        ms(0, &[0x90, 60, 96], &mut writer, t, 0);
        assert!(input.resume_monitor_after_gap(t).is_err());
        let (_, notes) = input.stop_take(t + Duration::from_millis(125)).unwrap();
        assert_eq!(notes[0].duration, 240);
        input
            .resume_monitor_after_gap(t + Duration::from_millis(150))
            .unwrap();
        ms(160, &[0xb0, 64, 127], &mut writer, t, 160);
        ms(170, &[0x90, 60, 96], &mut writer, t, 170);
        ms(180, &[0x80, 60, 0], &mut writer, t, 180);
        assert!(input.poll(t + Duration::from_millis(200), 120.));
        assert_eq!(input.take_monitor_events().unwrap().len(), 1);
        ms(220, &[0xb0, 64, 0], &mut writer, t, 220);
        assert!(input.poll(t + Duration::from_millis(230), 120.));
        assert!(matches!(
            input.take_monitor_events().unwrap().as_slice(),
            [MonitorEvent::NoteOff { pitch: 60, .. }]
        ));
    }

    #[test]
    fn delayed_gate_batch_matches_live_drain_across_tempo_changes() {
        // All edges are measured in driver milliseconds. Compare against a
        // separate integer PPQ oracle, including the two sides of each tempo
        // boundary and a pedal-held release spanning several tempo changes.
        let tick = |ms: u64| -> u32 {
            let weighted = 120 * ms.min(50)
                + 90 * ms.saturating_sub(50).min(50)
                + 151 * ms.saturating_sub(100).min(60)
                + 77 * ms.saturating_sub(160);
            ((weighted * 960 + 30_000) / 60_000) as u32
        };
        let notes = [
            (1, 49),
            (49, 50),
            (50, 101),
            (89, 137),
            (103, 168),
            (177, 229),
        ];
        let mut expected = Vec::new();
        let mut packets = Vec::new();
        for (i, (on, off)) in notes.into_iter().enumerate() {
            let key = 60 + i as u8;
            packets.push((on, [0x90, key, 90]));
            packets.push((off, [0x80, key, 0]));
            expected.push((key, tick(on), tick(off) - tick(on)));
        }
        packets.extend([
            (10, [0x91, 72, 82]),
            (15, [0xb1, 64, 127]),
            (25, [0x81, 72, 0]),
            (201, [0xb1, 64, 0]),
        ]);
        expected.push((72, tick(10), tick(201) - tick(10)));
        packets.sort_by_key(|p| p.0);
        for delayed in [false, true] {
            let (mut input, mut writer, epoch) = started();
            ms(0, &[0xb0, 1, 0], &mut writer, epoch, 0);
            let mut next = packets.iter().peekable();
            for (cut, bpm) in [(50, 90.), (100, 151.), (160, 77.), (241, 77.)] {
                while next
                    .peek()
                    .is_some_and(|(time, _)| *time <= cut && (!delayed || cut == 241))
                {
                    let &(time, data) = next.next().unwrap();
                    ms(
                        time,
                        &data,
                        &mut writer,
                        epoch,
                        if delayed { cut } else { time },
                    );
                }
                assert!(input.poll(epoch + Duration::from_millis(cut), bpm));
            }
            assert!(next.next().is_none());
            let (_, actual) = input.stop_take(epoch + Duration::from_millis(245)).unwrap();
            let mut geometry: Vec<_> = actual
                .iter()
                .map(|n| (n.key, n.start, n.duration))
                .collect();
            geometry.sort_unstable();
            assert_eq!(geometry, expected, "delayed={delayed}");
        }
    }

    #[test]
    fn tempo_history_exhaustion_refuses_incomplete_capture_without_retiming() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0xb0, 1, 0], &mut writer, epoch, 0);
        for i in 1..=257 {
            let bpm = if i % 2 == 0 { 120. } else { 90. };
            assert!(input.poll(epoch + Duration::from_micros(i * 500), bpm));
        }
        // Still inside the driver's late-arrival allowance, but the take
        // no longer has the first tempo segment. Do not invent its timing.
        assert_eq!(input.take.as_ref().unwrap().history.len(), 256);
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 130);
        ms(132, &[0x80, 60, 0], &mut writer, epoch, 135);
        let error = input
            .stop_take(epoch + Duration::from_millis(150))
            .unwrap_err();
        assert!(error.contains("tempo history"), "{error}");
        assert_eq!(input.activity().0, 0);
        assert!(!input.recording());
    }

    #[test]
    fn tempo_reanchor_keeps_elapsed_ticks() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        input.poll(epoch + Duration::from_millis(500), 120.);
        // Doubling tempo must not rewrite elapsed time, only the rate ahead.
        input.poll(epoch + Duration::from_millis(500), 240.);
        ms(0, &[0x80, 60, 0], &mut writer, epoch, 1000);
        input.poll(epoch + Duration::from_millis(1010), 240.);
        let (_, notes) = input
            .stop_take(epoch + Duration::from_millis(1100))
            .unwrap();
        // 500ms at 120 (960 ticks) + 500ms at 240 (1920 ticks) = 2880.
        assert_eq!(notes[0].duration, 2880, "{notes:?}");
    }

    #[test]
    fn stop_closes_held_gates_and_empty_or_missing_takes_error() {
        let (mut input, mut writer, epoch) = started();
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        input.poll(epoch + Duration::from_millis(10), 120.);
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(500)).unwrap();
        assert_eq!(notes.len(), 1, "held gate closes at stop");
        assert_eq!(notes[0].duration, 960);
        assert!(input.stop_take(epoch).unwrap_err().contains("No take"));
        // Empty take is an explicit error, never a silent empty clip.
        let (mut input, _w, epoch) = started();
        assert_eq!(
            input
                .stop_take(epoch + Duration::from_millis(100))
                .unwrap_err(),
            "No notes played"
        );
    }

    #[test]
    fn bend_and_modulation_decode_per_channel() {
        let mut input = Input::new();
        let mut writer = input.inject("rig");
        let epoch = Instant::now();
        ms(0, &[0xe0, 0x00, 0x40], &mut writer, epoch, 0); // centre
        ms(0, &[0xb1, 1, 99], &mut writer, epoch, 0);
        input.poll(epoch + Duration::from_millis(10), 120.);
        assert_eq!(input.wheels(0).bend, 0);
        assert_eq!(input.wheels(1).modulation, 99);
        assert_eq!(input.wheels(0).modulation, 0, "channels own controllers");
        ms(0, &[0xe2, 0x00, 0x60], &mut writer, epoch, 0); // 0x60*128 - 8192
        input.poll(epoch + Duration::from_millis(20), 120.);
        assert_eq!(input.wheels(2).bend, 4096, "bend is LSB-first centred");
    }

    #[test]
    fn drain_processes_each_packet_exactly_once() {
        let mut input = Input::new();
        let mut writer = input.inject("rig");
        let epoch = Instant::now();
        input.start_take(epoch, 120., 0).unwrap();
        ms(0, &[0x90, 60, 85], &mut writer, epoch, 0);
        for _ in 0..8 {
            input.poll(epoch + Duration::from_millis(5), 120.);
        }
        ms(0, &[0x80, 60, 0], &mut writer, epoch, 100);
        input.poll(epoch + Duration::from_millis(110), 120.);
        let (_, notes) = input.stop_take(epoch + Duration::from_millis(200)).unwrap();
        assert_eq!(notes.len(), 1, "no double processing: {notes:?}");
    }
}
