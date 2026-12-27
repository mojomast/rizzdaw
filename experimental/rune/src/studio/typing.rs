//! Notes typing, the playable keybed and armed MIDI share one worker and one audio owner. Never
//! route text fields or command chords here. The device callback only sees IDs.
use super::{Page, Studio, forge::keybed};
use rizz_core::Track;
use rizz_engine::forge_studio::LiveBases;
use rizzdaw_rune::controller::{
    forge::live_midi,
    monitor::{Input, Voice},
};
use rune::{Key, KeyEvent, Tx};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

const KEYS: &[u8] = b"awsedftgyhujk";
const FIRST_PITCH: u8 = 60;

#[cfg(feature = "manifold-experimental")]
use rizzdaw_rune::controller::manifold::{Source, inspect, voice::Audition};

enum Ready {
    Forge(Voice),
    #[cfg(feature = "manifold-experimental")]
    Native(Box<Audition>),
}

#[derive(Default)]
pub struct State {
    target: Option<Target>,
    held: u16,
    take_pointer: Option<u8>,
    recent: [Option<crate::performance_capture::Target>; 16],
    keybed_opens: crate::performance_capture::Openings,
    midi_opens: crate::performance_capture::Openings,
    // Only one preparation in flight, even while browsing rapidly.
    preparing: Option<mpsc::Receiver<Result<Ready, String>>>,
    discarded: bool,
    ready: bool,
    suspended: bool,
}

struct Target {
    preview_revision: Option<u64>,
    // Keep the immutable instrument snapshot, including rack macro bases.
    track: Arc<Track>,
    keybed: bool,
    rate: u32,
    bpm: f64,
}

pub fn focus(s: &mut Studio, focused: bool) {
    if focused && s.typing.suspended {
        // The driver can enqueue notes while the window is unfocused even
        // when the UI never got a chance to poll during the interruption.
        crate::midiin::reset_gates(s);
        // Blur may already have retired the take before the menu closed.
        // Reset the monitor's pedal and reject delayed unfocused packets
        // before they can turn a fresh key release into a sustained note.
        if s.midiin.monitor
            && !s.midiin.input.recording()
            && let Err(err) = crate::performance_take::resume_monitor(s, std::time::Instant::now())
        {
            s.notice = format!("MIDI interrupted · {err} · {}", s.notice);
        }
    }
    s.typing.suspended = !focused;
    if !focused {
        cancel(s);
        #[cfg(feature = "workspace-experimental")]
        crate::grain_panel::window_focus(s, focused);
    }
}

pub fn cancel(s: &mut Studio) {
    reset_gates(s);
    if s.typing.ready {
        sync_preview(s, true);
    }
    s.typing.target = None;
    s.typing.ready = false;
    s.typing.discarded = true;
}

/// Record pre-roll ends the current gates without replacing a prepared voice.
pub fn reset_gates(s: &mut Studio) {
    let at = std::time::Instant::now();
    crate::performance_take::retire(s, at);
    if s.typing.target.is_some() {
        s.song.ctl.panic_monitor();
    }
    clear_owners(s, at);
    crate::midiin::reset_gates(s);
}

pub(super) fn clear_owners(s: &mut Studio, at: std::time::Instant) {
    s.recent.retire(at);
    s.typing.recent.fill(None);
    s.typing.keybed_opens.clear();
    s.typing.midi_opens.clear();
    s.typing.held = 0;
    s.typing.take_pointer = None;
    keybed::reset(s);
}

fn keyboard_page(s: &Studio) -> bool {
    if crate::timeline_tools::sounds_visible(s) {
        return s
            .song
            .doc()
            .tracks()
            .get(s.track)
            .is_some_and(|t| live_midi(t));
    }
    #[cfg(feature = "manifold-experimental")]
    if s.page == Page::Notes
        && s.song
            .doc()
            .tracks()
            .get(s.track)
            .is_some_and(|t| native_candidate(t))
    {
        return crate::native_part::previewable(s);
    }
    #[cfg(all(feature = "manifold-experimental", feature = "workspace-experimental"))]
    if s.page != Page::Notes {
        return crate::native_part::workspace_preview(s);
    }
    s.page == Page::Notes
}

// The split shares a window with Arrange. Only the explicit preview stop
// borrows its letter keys and monitor; mounting the pane alone does neither.
fn keyboard_focus(s: &Studio, tx: &Tx) -> bool {
    if crate::timeline_tools::sounds_visible(s) {
        return tx.focus_within("sounds-perform") && keyboard_page(s);
    }
    (s.page == Page::Notes || tx.focus_within("strings-keys") || tx.focus_within("part-keys"))
        && keyboard_page(s)
}

fn selected(s: &Studio) -> Option<&Arc<Track>> {
    if s.menus.input_cutoff().is_some() {
        return None;
    }
    eligible_track(s)
}

fn eligible_track(s: &Studio) -> Option<&Arc<Track>> {
    if (!keyboard_page(s) && !keybed::eligible(s) && !crate::midiin::monitoring(s))
        || s.typing.suspended
        || s.lost
        || s.welcome.is_some()
        || s.prompt.is_some()
        || s.commands.is_open()
        || s.link.open
        || s.dock.modal()
        || s.tour.is_some()
    {
        return None;
    }
    let track = s.song.doc().tracks().get(s.track)?;
    #[cfg(feature = "manifold-experimental")]
    if native_candidate(track) {
        return Some(track);
    }
    let slot = track.native_instrument()?;
    (slot.enabled && live_midi(track) && !rizz_engine::freeze::is_frozen(track)).then_some(track)
}

#[cfg(feature = "manifold-experimental")]
pub(crate) fn native_candidate(track: &Track) -> bool {
    track.native_instrument().is_none()
        && !rizz_engine::freeze::is_frozen(track)
        && track
            .passthrough()
            .as_json()
            .is_some_and(|json| json.contains("\"org.rizzdaw.experimental.manifold\""))
}

fn matches(s: &Studio) -> bool {
    selected(s).is_some_and(|track| matches_track(s, track))
}

fn matches_track(s: &Studio, track: &Arc<Track>) -> bool {
    let Some(target) = &s.typing.target else {
        return false;
    };
    Arc::ptr_eq(&target.track, track)
        && target.keybed == keybed::eligible(s)
        && target.rate == s.song.ctl.render_rate()
        && target.bpm == s.song.doc().tempo().get()
}

/// Menu acquisition silenced the voice. Only a still-valid monitored take
/// can retain its preparation; no keyboard or live MIDI is admitted here.
pub(super) fn paused_take(s: &Studio, tx: &Tx) -> Option<std::time::Instant> {
    let cutoff = s.menus.input_cutoff()?;
    (s.performance_take.recording()
        && !tx.text_focused()
        && crate::midiin::monitoring(s)
        && eligible_track(s)
            .is_some_and(|track| s.typing.target.is_none() || matches_track(s, track)))
    .then_some(cutoff)
}

pub fn ready(s: &Studio) -> bool {
    s.typing.ready && matches(s)
}

/// A pending first tap need not have prepared a voice. Never start one at Stop.
pub(super) fn stop_eligible(s: &Studio, tx: &Tx) -> bool {
    !tx.text_focused() && selected(s).is_some() && (s.typing.target.is_none() || matches(s))
}

pub fn warming(s: &Studio) -> bool {
    s.typing.preparing.is_some() && matches(s)
}

/// Accept a first press even before the first poll. A superseded worker must
/// finish before another starts; only the latest target keeps input ownership.
pub fn begin(s: &mut Studio, tx: &mut Tx) -> bool {
    if tx.text_focused() || selected(s).is_none() {
        cancel(s);
        return false;
    }
    if !matches(s) {
        // A cold first batch already established its controller owners.
        // Cancelling a nonexistent target would discard them before CC121.
        if s.typing.target.is_some() {
            cancel(s);
        }
        prepare(s, tx);
    }
    if !s.typing.ready && s.typing.preparing.is_none() {
        s.notice = "Keyboard unavailable · release and try again".into();
        cancel(s);
        return false;
    }
    true
}

fn prepare(s: &mut Studio, tx: &mut Tx) {
    if s.typing.target.is_some() {
        return;
    }
    let Some(track) = selected(s).cloned() else {
        return;
    };
    let rate = s.song.ctl.render_rate();
    let bpm = s.song.doc().tempo().get();
    s.typing.target = Some(Target {
        preview_revision: None,
        track: track.clone(),
        keybed: keybed::eligible(s),
        rate,
        bpm,
    });
    if s.typing.preparing.is_some() {
        // A cancelled preparation is still in flight. Its reply is discarded
        // before the queued target is prepared, even if the track matches again.
        return;
    }
    s.typing.discarded = false;
    let (send, receive) = mpsc::sync_channel(1);
    #[cfg(feature = "manifold-experimental")]
    let doc = s.song.doc().clone();
    let worker = std::thread::Builder::new()
        .name("instrument-monitor".into())
        .spawn(move || {
            #[cfg(feature = "manifold-experimental")]
            if native_candidate(&track) {
                let result = match inspect(&doc, track.id(), true) {
                    Ok(Source::Native(state)) => Audition::prepare(&state, rate)
                        .map(Ready::Native)
                        .map_err(|e| e.to_string()),
                    _ => Err("Manifold unavailable · source preserved".into()),
                };
                let _ = send.send(result);
                return;
            }
            let result =
                Voice::prepare_following(&track, rate, rizz_engine::forge_studio::MAX_FRAMES, bpm)
                    .map(Ready::Forge)
                    .map_err(|_| "Unable to prepare Forge monitor".to_owned());
            let _ = send.send(result);
        });
    match worker {
        Ok(_) => {
            s.typing.preparing = Some(receive);
            tx.wake_after(Duration::from_millis(8));
        }
        Err(err) => {
            reset_gates(s);
            s.notice = format!("Monitor unavailable: {err}");
            s.midiin.monitor = false;
        }
    }
}

/// Accepted typing gestures, including cold preparation. Only the matching
/// track can display them. MIDI and pointer ownership are separate.
pub(crate) fn held_pitch(s: &Studio, pitch: u8) -> bool {
    let Some(index) = pitch.checked_sub(FIRST_PITCH) else {
        return false;
    };
    usize::from(index) < KEYS.len() && s.typing.held & (1 << index) != 0 && matches(s)
}

fn note(index: usize, down: bool) -> Input {
    let pitch = FIRST_PITCH + index as u8;
    let note_id = 0x10000 + index as i32;
    if down {
        Input::NoteOn {
            sample: 0,
            channel: 0,
            pitch,
            note_id,
            velocity: 96. / 127.,
        }
    } else {
        Input::NoteOff {
            sample: 0,
            channel: 0,
            pitch,
            note_id,
        }
    }
}

// Keep pointer ownership independent of typing the same pitch, including
// while the shared monitor is preparing. Only the current take can open it.
fn pointer_event(pitch: u8, down: bool) -> Input {
    let note_id = 0x38000 + i32::from(pitch);
    if down {
        Input::NoteOn {
            sample: 0,
            channel: 0,
            pitch,
            note_id,
            velocity: 96. / 127.,
        }
    } else {
        Input::NoteOff {
            sample: 0,
            channel: 0,
            pitch,
            note_id,
        }
    }
}

pub(super) fn pointer_pitch(s: &Studio) -> Option<u8> {
    s.typing.take_pointer
}

pub(super) fn take_pointer(s: &mut Studio, pitch: u8, down: bool, tx: &mut Tx) {
    if down {
        if !s.performance_take.recording()
            || !crate::timeline_tools::sounds_visible(s)
            || s.typing.take_pointer.is_some()
            || !begin(s, tx)
            || !s.performance_take.recording()
        {
            return;
        }
        s.typing.take_pointer = Some(pitch);
        tx.focus("sounds-perform", true);
    } else if s.typing.take_pointer == Some(pitch) {
        s.typing.take_pointer = None;
    } else {
        return;
    }
    let at = std::time::Instant::now();
    let events = [pointer_event(pitch, down)];
    send(s, &events);
    capture_original_at(s, Origin::Keybed, at, &events);
}

// The installed snapshot owns the cache. Never replace the voice (or its
// note owners) just because the editor changed or discarded a draft.
fn sync_preview(s: &mut Studio, clear: bool) {
    let Some(target) = &s.typing.target else {
        return;
    };
    let Some(slot) = target.track.native_instrument() else {
        return;
    };
    let track = target.track.id();
    let draft = super::forge::monitor_draft(s)
        .filter(|d| !clear && d.target().track == track && d.target().slot == slot.id);
    let revision = draft.map(|d| d.edit_revision());
    if revision == target.preview_revision {
        return;
    }
    let bases = draft
        .filter(|d| d.dirty())
        .and_then(|d| LiveBases::between(d.original(), d.preview().patch()))
        .unwrap_or_default();
    match s.song.ctl.update_forge_preview(track, slot.id, bases) {
        Ok(()) => {
            if let Some(target) = &mut s.typing.target {
                target.preview_revision = revision;
            }
        }
        Err(err) => s.notice = err.to_string(),
    }
}

pub(super) enum Origin {
    Keybed,
    Midi,
}

/// Pointer gestures originate on the UI thread.
pub(super) fn capture_original(s: &mut Studio, source: Origin, events: &[Input]) {
    capture_original_at(s, source, std::time::Instant::now(), events);
}

/// Use the callback time for device gates. Cold monitor replay bypasses
/// this path: it never represents another performance.
pub(super) fn capture_original_at(
    s: &mut Studio,
    source: Origin,
    at: std::time::Instant,
    events: &[Input],
) {
    if (!s.recent.enabled() && !s.performance_take.recording()) || !matches(s) {
        return;
    }
    let Some(target) = s.typing.target.as_ref() else {
        return;
    };
    let track = target.track.id();
    crate::performance_take::accept(s, track, at, events);
    let openings = match source {
        Origin::Keybed => &mut s.typing.keybed_opens,
        Origin::Midi => &mut s.typing.midi_opens,
    };
    for &event in events {
        openings.accept(&mut s.recent, s.session_id, track, at, event);
    }
}

pub fn send(s: &mut Studio, events: &[Input]) {
    if !matches(s) {
        cancel(s);
    } else if s.typing.ready {
        // Includes cold-install replay. Preview errors must never eat a release.
        if events.iter().any(|e| matches!(e, Input::NoteOn { .. })) {
            sync_preview(s, false);
        }
        if let Err(err) = s.song.ctl.monitor_inputs(events) {
            cancel(s);
            s.notice = err.to_string();
        }
    }
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    #[cfg(feature = "manifold-experimental")]
    if s.song.ctl.take_manifold_rejection() {
        reset_gates(s);
        s.notice="Plucked String · notes released · check pitch range or reduce simultaneous MIDI events".into();
        return true;
    }
    if paused_take(s, tx).is_some() {
        return false;
    }
    let active = !tx.text_focused()
        && (keyboard_focus(s, tx) || keybed::eligible(s) || crate::midiin::monitoring(s));
    let cancelled = s.typing.target.is_some() && (!active || !matches(s));
    if cancelled {
        cancel(s);
    }
    if let Some(rx) = &s.typing.preparing {
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(8));
                return cancelled;
            }
            Err(_) => Err("Keyboard preparation stopped".into()),
            Ok(result) => result,
        };
        s.typing.preparing = None;
        if s.typing.discarded {
            s.typing.target = None;
        } else if let Some(target) = &s.typing.target {
            match result.and_then(|voice| {
                match voice {
                    Ready::Forge(v) => {
                        s.song
                            .ctl
                            .install_track_monitor(v, target.rate, &target.track)
                    }
                    #[cfg(feature = "manifold-experimental")]
                    Ready::Native(v) => s.song.ctl.install_manifold_preview(v, &target.track),
                }
                .map_err(|e| e.to_string())
            }) {
                Ok(()) => {
                    s.typing.ready = true;
                    #[cfg(feature = "manifold-experimental")]
                    if native_candidate(&target.track) {
                        crate::native_part::start_audition(s);
                    }
                    // Released while loading? Never play a late attack.
                    let mut attacks = Vec::new();
                    crate::midiin::replay_expression(s, &mut attacks);
                    attacks.extend(
                        (0..KEYS.len())
                            .filter(|i| s.typing.held & (1 << i) != 0)
                            .map(|i| note(i, true)),
                    );
                    keybed::replay(s, &mut attacks);
                    if let Some(pitch) = s.typing.take_pointer {
                        attacks.push(pointer_event(pitch, true));
                    }
                    crate::midiin::replay(s, &mut attacks);
                    send(s, &attacks);
                }
                Err(message) => {
                    s.notice = message;
                    reset_gates(s);
                    s.midiin.monitor = false;
                }
            }
            return true;
        }
    }
    if active {
        prepare(s, tx);
        if s.typing.ready {
            sync_preview(s, false);
        }
    }
    cancelled
}

fn index(ev: &KeyEvent) -> Option<usize> {
    let byte = match &ev.key {
        Key::Text(t) if t.len() == 1 => t.as_bytes()[0],
        Key::Command(c) if c.is_ascii() => *c as u8,
        _ => return None,
    };
    KEYS.iter().position(|k| *k == byte.to_ascii_lowercase())
}

pub fn down(s: &mut Studio, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !keyboard_focus(s, tx)
        || !matches!(&ev.key, Key::Text(_))
        || ev.mods.cmd
        || ev.mods.ctrl
        || ev.mods.logo
        || ev.mods.alt
        || tx.text_focused()
        || selected(s).is_none()
    {
        return false;
    }
    let Some(i) = index(ev) else {
        return false;
    };
    if tx.key_repeat() || !begin(s, tx) {
        return true;
    }
    if s.typing.held & (1 << i) == 0 {
        s.typing.held |= 1 << i;
        tx.instant();
        let at = std::time::Instant::now();
        if let Some(track) = s.typing.target.as_ref().map(|t| t.track.id()) {
            crate::performance_take::accept(s, track, at, &[note(i, true)]);
        }
        if let Some(owner) = s.typing.target.as_ref()
            && let Some(stamp) = s.recent.arm(s.session_id, owner.track.id())
        {
            s.typing.recent[i] = Some(stamp);
            s.recent.push(stamp, at, tx.text_focused(), note(i, true));
        }
        if s.typing.ready {
            send(s, &[note(i, true)]);
        }
    }
    true
}

pub fn up(s: &mut Studio, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(i) = index(ev) else {
        return false;
    };
    if s.typing.held & (1 << i) == 0 {
        return false;
    }
    s.typing.held &= !(1 << i);
    tx.instant();
    let at = std::time::Instant::now();
    if let Some(track) = s.typing.target.as_ref().map(|t| t.track.id()) {
        crate::performance_take::accept(s, track, at, &[note(i, false)]);
    }
    if let Some(stamp) = s.typing.recent[i].take() {
        s.recent.push(stamp, at, tx.text_focused(), note(i, false));
    }
    if s.typing.ready {
        send(s, &[note(i, false)]);
    }
    true
}

fn held_keys(s: &Studio) -> String {
    KEYS.iter()
        .enumerate()
        .filter(|(i, _)| s.typing.held & (1 << i) != 0)
        .map(|(_, k)| char::from(k.to_ascii_uppercase()))
        .collect()
}

#[cfg(feature = "manifold-experimental")]
pub(crate) fn strings_keys(s: &Studio) -> String {
    if matches(s) && s.typing.held != 0 {
        let state = if s.typing.ready { "Dry" } else { "Preparing" };
        format!("{state} · held {}", held_keys(s))
    } else {
        "Dry · click, then hold A W S E D F T G Y H U J K".into()
    }
}

pub fn status(s: &Studio) -> Option<String> {
    if s.page != Page::Notes || !keyboard_page(s) || !matches(s) {
        return None;
    }
    let notes = held_keys(s);
    #[cfg(feature = "manifold-experimental")]
    if selected(s).is_some_and(|t| native_candidate(t)) {
        return Some(if notes.is_empty() {
            "Manifold · dry preview · A W S E D F T G Y H U J K   /   C4–C5".into()
        } else {
            format!("Manifold · dry preview · held {notes}   /   Stop releases all")
        });
    }
    Some(if notes.is_empty() {
        "Forge · A W S E D F T G Y H U J K   /   C4–C5".into()
    } else {
        format!("Forge · held {notes}   /   Stop releases all")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::TrackId;
    use rune::{Env, Runtime};
    use std::{fs, sync::Arc, time::Instant};

    #[test]
    fn instrument_chord_and_cancellation_keep_source_editable() -> anyhow::Result<()> {
        struct Folder(std::path::PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = Folder(std::env::temp_dir().join(format!("keys-{}", TrackId::new())));
        fs::create_dir(&dir.0)?;
        let path = crate::Controller::create(&dir.0.join("New.rizz"))?;
        let s = Studio::new(crate::Score::load(&path, true)?);
        let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.state.apply_action("track-forge");
        assert!(rt.state.page == Page::Notes, "{}", rt.state.notice);
        let source = rt.state.song.doc().clone();
        let lane = rt.state.track;
        assert!(live_midi(&source.tracks()[lane]));
        let key = |c: char| KeyEvent::from(Key::Text(c.to_string()));
        rt.update(|s, tx| {
            for c in ['a', 'd', 'g', 'g'] {
                assert!(crate::studio_key_capture(s, &key(c), tx));
            }
            assert_eq!(s.typing.held.count_ones(), 3);
            let held: Vec<_> = (0..=127).filter(|&p| held_pitch(s, p)).collect();
            assert_eq!(held, [60, 64, 67]);
            assert!(up(s, &key('D'), tx));
            assert!(!held_pitch(s, 64));
            assert!(held_pitch(s, 60) && held_pitch(s, 67));
            assert!(!up(s, &key('d'), tx));
            assert!(!down(s, &KeyEvent::from(Key::Command('a')), tx));
        });
        let until = Instant::now() + Duration::from_secs(15);
        while !rt.state.typing.ready && Instant::now() < until {
            rt.update(|s, tx| {
                poll(s, tx);
            });
            std::thread::sleep(Duration::from_millis(4));
        }
        assert!(rt.state.typing.ready, "{}", rt.state.notice);
        assert!(status(&rt.state).unwrap().contains("AG"));
        rt.state.stop_transport();
        assert_eq!(rt.state.typing.held, 0);
        assert!(!(0..=127).any(|p| held_pitch(&rt.state, p)));
        rt.update(|s, tx| {
            assert!(down(s, &key('s'), tx));
            assert!(held_pitch(s, 62));
            s.select_track(0);
            assert!(!held_pitch(s, 62));
            assert!(!up(s, &key('s'), tx));
            assert!(!down(s, &key('a'), tx));
        });
        assert!(Arc::ptr_eq(&source, rt.state.song.doc()));
        rt.state
            .song
            .ctl
            .add_note(&source.tracks()[lane].clips()[0], 4000, 64, 95)?;
        let saved = rt.state.song.ctl.save_copy()?;
        let mut reopened = crate::Controller::open(saved, true)?;
        let clip = reopened.project().tracks()[lane].clips()[0].clone();
        assert_eq!(crate::Controller::midi_grid(&clip)?.notes[0].start, 4000);
        reopened.add_note(&clip, 4120, 71, 102)?;
        Ok(())
    }
}
