//! Manual and bounded takes. Page changes don't redirect the armed track.
use super::{Page, Palette, Studio};
use rizzdaw_rune::controller::record::{
    Capture, InputDevice, Length, MAX_BARS, MAX_PASSES, Phase, Settings, input_devices,
};
use rune::{El, Shape, Tx, canvas, el};
use std::thread::{Builder, JoinHandle};
use std::time::Duration;

#[cfg(feature = "workspace-experimental")]
#[path = "record/header.rs"]
mod header;
#[path = "record/inline.rs"]
mod strip;
#[cfg(feature = "workspace-experimental")]
#[path = "record/timing.rs"]
mod timing;

#[derive(Default)]
pub struct State {
    take: Capture,
    settings: Settings,
    devices: Vec<InputDevice>,
    scan: Option<JoinHandle<Result<Vec<InputDevice>, String>>>,
    #[cfg(feature = "workspace-experimental")]
    timing: timing::State,
    generation: u64,
    #[cfg(feature = "workspace-experimental")]
    punch: Option<(f64, f64)>,
}

impl State {
    /// Shared header identity: a new audio arm or MIDI take can reuse the
    /// same device, track, start tick and unchanged document revision.
    pub(super) fn next_capture(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// Block close and project changes until even an unimportable WAV is dismissed.
    pub fn active(&self) -> bool {
        self.take.phase() != Phase::Idle
    }

    pub(super) fn take_owner(&self) -> Option<rizz_core::TrackId> {
        self.take.track()
    }

    fn selected(&self) -> Option<usize> {
        let id = self.settings.device.as_ref()?;
        self.devices.iter().position(|device| &device.id == id)
    }

    fn missing(&self) -> bool {
        self.settings.device.is_some() && self.selected().is_none()
    }

    fn next_device(&mut self) {
        let next = if self.settings.device.is_none() {
            self.devices.first()
        } else {
            self.selected().and_then(|i| self.devices.get(i + 1))
        };
        self.settings.device = next.map(|d| d.id.clone());
        self.settings.channel = 0;
    }
}

// Loop edges need not fall on whole bars. Apply the controller's total
// duration limit in ticks, including after an existing loop is resized.
fn pass_limit(s: &Studio) -> u16 {
    use rizz_core::time::TICKS_PER_BAR;
    let duration = match s.record.settings.length {
        Length::Manual => return 1,
        Length::Bars(n) => i64::from(n) * TICKS_PER_BAR,
        Length::PunchLoop => match s.song.doc().loop_range() {
            Some((a, b)) => b.get().saturating_sub(a.get()),
            None => return 0,
        },
    };
    if duration <= 0 {
        return 0;
    }
    (i64::from(MAX_BARS) * TICKS_PER_BAR / duration).min(i64::from(MAX_PASSES)) as u16
}

fn set_length(s: &mut Studio, length: Length) {
    s.record.settings.length = length;
    s.record.settings.passes = s.record.settings.passes.min(pass_limit(s).max(1));
}

fn next_length(s: &mut Studio) {
    let length = match s.record.settings.length {
        Length::Manual => Length::Bars(1),
        Length::Bars(n) if n < MAX_BARS => Length::Bars(n * 2),
        Length::Bars(_) => Length::PunchLoop,
        Length::PunchLoop => Length::Manual,
    };
    set_length(s, length);
}

fn next_pass(s: &mut Studio) {
    let limit = pass_limit(s).max(1);
    let passes = &mut s.record.settings.passes;
    *passes = if *passes >= limit { 1 } else { *passes + 1 };
}

fn channel_down(s: &mut Studio) {
    let ch = &mut s.record.settings.channel;
    *ch = ch.saturating_sub(1);
}

fn channel_up(s: &mut Studio) {
    let ch = &mut s.record.settings.channel;
    *ch = (*ch + 1).min(63);
}

fn scan(s: &mut Studio) {
    if s.record.scan.is_some() || s.null || s.lost || s.record.take.running() {
        return;
    }
    match Builder::new()
        .name("input-list".into())
        .spawn(input_devices)
    {
        Ok(handle) => {
            s.record.scan = Some(handle);
            s.notice = "Finding inputs…".into();
        }
        Err(e) => s.notice = e.to_string(),
    }
}

pub(crate) fn open_here(s: &mut Studio) {
    s.switch(Page::Record);
    if s.page != Page::Record {
        return;
    }
    s.notice = if s.record.active() {
        "Existing audio take · check the armed track before continuing"
    } else if s.playing {
        "Pause at the desired start before recording audio"
    } else if s.record.settings.length == Length::PunchLoop {
        "Punch uses the loop start · choose Manual to record at the cursor"
    } else {
        "Check the start below · Arm then Start for audio, or choose Record MIDI"
    }
    .into();
}

fn arm(s: &mut Studio) {
    if s.performance_take.active() {
        s.notice = "Keep or cancel the instrument take first".into();
        return;
    }
    let Some(target) = s.song.doc().tracks().get(s.track).map(|t| t.id()) else {
        s.notice = "Select a track first".into();
        return;
    };
    s.notice = match s.record.take.arm(&mut s.song.ctl, target) {
        Ok(()) => {
            s.record.next_capture();
            #[cfg(feature = "workspace-experimental")]
            {
                s.record.punch = None;
            }
            "Armed. Start will open the selected input.".into()
        }
        Err(e) => e.to_string(),
    };
}

// Present the same concrete input blockers on the armed page and at admission.
// The controller remains authoritative for the track, clock and take itself.
fn input_blockers(s: &Studio) -> Option<String> {
    let mut issues = Vec::new();
    if s.lost {
        issues.push("Reconnect audio in Settings");
    } else if s.null {
        issues.push("Choose a live output in Settings to record");
    }
    if s.record.scan.is_some() {
        issues.push("Wait for the input scan");
    } else if s.record.missing() {
        issues.push("Select another input or rescan");
    }
    (!issues.is_empty()).then(|| issues.join(" · "))
}

fn start(s: &mut Studio) {
    if let Some(reason) = start_blockers(s) {
        s.notice = reason;
        return;
    }
    s.notice = match s.record.take.start_at_cursor(
        &mut s.song.ctl,
        s.record.settings.clone(),
        Some(s.position),
    ) {
        Ok(()) => {
            #[cfg(feature = "workspace-experimental")]
            {
                s.record.punch = header::configured_punch(s);
            }
            if s.record.settings.length == Length::Manual {
                "Input requested · Stop recording to finalize the WAV".into()
            } else {
                "Input requested · Recording stops automatically".into()
            }
        }
        Err(e) => e.to_string(),
    };
}

fn cancel(s: &mut Studio) {
    let phase = s.record.take.phase();
    s.record.take.cancel();
    s.notice = match phase {
        Phase::Armed => "Track disarmed",
        Phase::Unimportable => "Dismissed · WAV kept in the project folder",
        _ => "Cancelled · Any saved WAV stays in the project folder",
    }
    .into();
}

fn commit(s: &mut Studio) {
    // Studio::run handles reindexing, history and dirty-state updates.
    let mut take = std::mem::take(&mut s.record.take);
    let count = take.pass();
    let mut placed = None;
    s.run(|ctl| {
        placed = Some(take.commit(ctl)?);
        Ok(())
    });
    s.record.take = take;
    if let Some(id) = placed
        && let Some((track, clip)) = s
            .song
            .doc()
            .tracks()
            .iter()
            .enumerate()
            .find_map(|(i, t)| t.clips().iter().position(|c| c.id() == id).map(|j| (i, j)))
    {
        s.select_clip(track, clip);
        s.first = track;
        s.scroll(0);
        if s.page != Page::Arrange && !s.midiin.active() {
            s.switch(Page::Arrange);
        }
        s.notice = if count > 1 {
            format!("{count} takes stacked · Last pass audible · Save to keep the edit")
        } else {
            "Take added · Save the project to keep the edit".into()
        };
    }
}

/// Keep draining the recorder even with another page visible.
pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    // Studio publishes the next transport frame later in this same poll.
    #[cfg(feature = "workspace-experimental")]
    let refresh =
        s.page == Page::Record && !s.lost && (s.playing || s.pending > 0 || s.frame.is_none());
    #[cfg(not(feature = "workspace-experimental"))]
    let refresh = false;
    if let Some(handle) = s.record.scan.take() {
        if !handle.is_finished() {
            s.record.scan = Some(handle);
            tx.wake_after(Duration::from_millis(75));
            return refresh;
        }
        s.notice = match handle.join() {
            Ok(Ok(devices)) => {
                s.record.devices = devices;
                if s.record.missing() {
                    "Selected input missing · Choose another input or rescan".into()
                } else {
                    format!("{} inputs found", s.record.devices.len())
                }
            }
            Ok(Err(e)) => format!("Input scan: {e}"),
            Err(_) => "Input scan failed".into(),
        };
        return true;
    }
    if !s.record.take.running() {
        return refresh;
    }
    if let Err(e) = s.record.take.poll() {
        s.notice = if s.record.take.phase() == Phase::Unimportable {
            "Recording not imported · Review saved WAVs in Arrange or Record".into()
        } else {
            format!("Recording: {e:#}")
        };
    } else if s.record.take.running() {
        tx.wake_after(Duration::from_millis(75));
    } else if s.record.take.phase() == Phase::Ready {
        s.notice = format!(
            "{} audio pass(es) saved · Keep to add to the project or leave WAVs on disk",
            s.record.take.pass()
        );
    }
    true
}

/// Join a finished read-only timing review even when another page is visible.
#[cfg(feature = "workspace-experimental")]
pub fn timing_poll(s: &mut Studio, tx: &mut Tx) -> bool {
    timing::poll(s, tx)
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    #[cfg(feature = "workspace-experimental")]
    {
        header::view(s, p, w, h)
    }
    #[cfg(not(feature = "workspace-experimental"))]
    {
        controls(s, p, w, h)
    }
}

pub(crate) fn location(tick: i64) -> String {
    let tick = tick.max(0);
    let beat = tick / rizz_core::PPQ;
    let sub = tick % rizz_core::PPQ;
    let mut text = format!("Bar {} · Beat {}", beat / 4 + 1, beat % 4 + 1);
    if sub != 0 {
        text.push_str(&format!(" + {sub} ticks"));
    }
    text
}

fn target_name(s: &Studio) -> String {
    let tracks = s.song.doc().tracks();
    let index = match s.record.take.track() {
        Some(id) => tracks.iter().position(|t| t.id() == id),
        None => Some(s.track),
    };
    index
        .and_then(|i| {
            tracks.get(i).map(|t| {
                format!(
                    "{:02}    {}",
                    i + 1,
                    t.name().chars().take(28).collect::<String>()
                )
            })
        })
        .unwrap_or_else(|| "No target track".into())
}

fn start_position(s: &Studio) -> String {
    // Arm locks only the destination. Start samples the cursor or punch range.
    if let Some(tick) = s.record.take.tick() {
        format!("Take start   /   {}", location(tick))
    } else if s.record.settings.length == Length::PunchLoop {
        s.song.doc().loop_range().map_or_else(
            || "Punch · Set a loop range in Arrange".to_owned(),
            |(a, b)| format!("Punch   /   {} → {}", location(a.get()), location(b.get())),
        )
    } else {
        format!("Cursor start   /   {}", location(s.position))
    }
}

fn start_blockers(s: &Studio) -> Option<String> {
    input_blockers(s).or_else(|| {
        if s.record.settings.length == Length::PunchLoop && s.song.doc().loop_range().is_none() {
            Some("Set a loop before arming, or choose another length".into())
        } else if s.record.settings.passes > pass_limit(s) {
            Some(format!(
                "Shorten the range or reduce passes · {MAX_BARS} bars total"
            ))
        } else {
            None
        }
    })
}

type Action = (&'static str, &'static str, fn(&mut Studio));

fn primary(
    phase: Phase,
    offline: bool,
    blocked: bool,
    length: Length,
    passes: u16,
) -> Option<Action> {
    match phase {
        Phase::Idle if !offline => Some(("rec-arm", "Arm track", arm)),
        Phase::Armed if !blocked => Some(("rec-start", "Start recording", start)),
        Phase::Recording if length == Length::Manual => {
            Some(("rec-stop", "Stop recording", |s| s.record.take.stop()))
        }
        Phase::Ready if passes > 1 => Some(("rec-commit", "Keep takes", commit)),
        Phase::Ready => Some(("rec-commit", "Keep take", commit)),
        _ => None,
    }
}

fn device_name(state: &State) -> String {
    match state.selected() {
        Some(i) => format!(
            "{} · {}",
            i + 1,
            state.devices[i].name.chars().take(24).collect::<String>()
        ),
        None if state.settings.device.is_some() => "Missing input".into(),
        None => "System default input".into(),
    }
}

fn routes(cfg: &Settings) -> [String; 2] {
    let first = cfg.channel + 1;
    [
        format!("Mono {first}"),
        format!("Stereo {first} + {}", first + 1),
    ]
}

fn inline_available(s: &Studio) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::menu_open(s) {
        return false;
    }
    s.page == Page::Arrange
        && s.welcome.is_none()
        && s.prompt.is_none()
        && !s.project_path.active()
        && !s.commands.is_open()
        && !s.dock.modal()
        && !s.menus.is_open()
        && !s.edit.context.is_open()
        && !s.collect.reviewing()
        && !s.link.open
        && s.forge.replace.is_none()
        && s.tour.is_none()
}

/// Logical points; the timeline reserves this even during writer drain.
pub(crate) const INLINE_HEIGHT: f32 = 78.;

/// Rendering never enumerates devices. Only an explicit Start opens input.
pub(crate) fn inline(s: &Studio, p: &Palette, w: f32) -> El {
    let u = p.scale;
    let take = &s.record.take;
    let phase = take.phase();
    let cfg = &s.record.settings;
    let blocked =
        start_blockers(s).or_else(|| s.playing.then(|| "Stop playback before recording".into()));
    let offline = s.null || s.lost || s.song.doc().tracks().get(s.track).is_none();
    let action = primary(phase, offline, blocked.is_some(), cfg.length, take.pass());
    let secondary: Option<Action> = match phase {
        Phase::Idle | Phase::Finalizing => None,
        Phase::Armed => Some(("rec-disarm", "Disarm", cancel)),
        Phase::Unimportable => Some(("rec-dismiss", "Dismiss", cancel)),
        Phase::Ready => Some(("rec-cancel", "Skip edit", cancel)),
        _ => Some(("rec-cancel", "Cancel", cancel)),
    };
    let status = match phase {
        Phase::Idle => "Audio target".into(),
        Phase::Armed => "Armed".into(),
        Phase::Opening if take.beats_left() > 0 => {
            format!("Count-in · {} beats left", take.beats_left())
        }
        Phase::Opening => "Opening input…".into(),
        Phase::Recording => "Recording".into(),
        Phase::Finalizing => "Finalizing WAV…".into(),
        Phase::Ready if take.pass() == 1 => "Review · WAV saved".into(),
        Phase::Ready => format!("Review · {} WAVs saved", take.pass()),
        Phase::Unimportable => "WAV saved · Not imported".into(),
    };
    let title = format!("{status}   /   {}   ·   Monitoring off", target_name(s));
    let position = start_position(s);
    let detail = match phase {
        Phase::Idle | Phase::Armed => blocked.unwrap_or_else(|| {
            let hint = match cfg.length {
                Length::Manual => "Stop to finish",
                _ => "Auto-stop",
            };
            let count = match cfg.count_bars {
                1 => "1 bar",
                2 => "2 bars",
                _ => "off",
            };
            format!("{position}   /   {hint} · Count-in: {count}")
        }),
        Phase::Recording => {
            // Never substitute a transport or master level for the live input.
            let peak = match take.progress().and_then(|(_, peaks)| peaks.last().copied()) {
                None => "Waiting for input…".into(),
                Some(level) if level >= 1. => "Input · Full scale".into(),
                Some(level) if level > 0. => format!("Input {:.1} dBFS", 20. * level.log10()),
                Some(_) => "Input · Silence".into(),
            };
            format!(
                "{peak}   /   Pass {} of {}   /   {position}",
                take.pass(),
                cfg.passes
            )
        }
        Phase::Unimportable => take
            .import_error()
            .unwrap_or("Cannot verify WAV · Dismiss leaves files on disk")
            .to_owned(),
        Phase::Ready if take.pass() > 1 => {
            "Keep stacks all passes, last audible · Skip edit leaves WAVs on disk".into()
        }
        Phase::Ready => "Keep adds an undoable clip · Skip edit leaves the WAV on disk".into(),
        Phase::Finalizing => {
            "Closing input and checking WAVs · Wait before closing the project".into()
        }
        _ => position,
    };

    let stamp = strip::Stamp::new(s, phase);
    let mut strip = el()
        .key("arrange-record")
        .role("group")
        .label("Arrangement audio take")
        .size(w, INLINE_HEIGHT * u)
        .fill(p.panel);
    let mut x = w - 8. * u;
    if secondary.is_some() {
        x -= 72. * u;
    }
    if action.is_some() {
        x -= 116. * u;
    }
    if secondary.is_some() && action.is_some() {
        x -= 6. * u;
    }
    let width = (x - 18. * u).max(1.);
    for (button, size, active) in [(action, 116., true), (secondary, 72., false)] {
        let Some((key, label, handler)) = button else {
            continue;
        };
        let help = match key {
            "rec-arm" => "Lock the target track without opening input",
            "rec-start" => "Open the selected input and record with monitoring off",
            "rec-stop" => "Stop and finalize the WAV for review",
            "rec-cancel" | "rec-dismiss" => "Skip placement and leave any saved WAVs on disk",
            _ => label,
        };
        strip = strip.child(
            p.control(&format!("arrange-{key}"), label, size, active, move |s| {
                if stamp.current(s) && (key != "rec-start" || !s.playing) {
                    handler(s);
                }
            })
            .press_on_return()
            .help(help)
            .absolute(x, 8. * u),
        );
        x += (size + 6.) * u;
    }
    strip
        .child(
            p.label(&title, 13., 700., p.accent)
                .key("arrange-rec-target")
                .w(width)
                .truncate_middle()
                .help(title)
                .absolute(10. * u, 4. * u),
        )
        .child(
            p.label(&detail, 12., 500., p.dim)
                .key("arrange-rec-detail")
                .w(width)
                .truncate_middle()
                .help(detail)
                .absolute(10. * u, 23. * u),
        )
        .child(strip::row(s, p, w, stamp).absolute(0., 42. * u))
}

fn controls(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    // Stack the waveform and timing controls below the device controls on
    // compact Record pages. Leave the legacy unfeatured layout alone.
    let stacked = cfg!(feature = "workspace-experimental") && w < 860. * u;
    let right = if stacked { 28. } else { 442. };
    let offset = if stacked { 300. } else { 0. };
    let take = &s.record.take;
    let phase = take.phase();
    let offline = s.null || s.lost;
    let name = target_name(s);
    let cfg = &s.record.settings;
    let position = start_position(s);
    let blockers = start_blockers(s);
    let (status, hint) = match phase {
        Phase::Idle if offline => (
            "Input unavailable",
            "Choose live audio in Settings to record.",
        ),
        Phase::Idle => (
            "Standby",
            "Arm locks the track. Only Start recording opens the input.",
        ),
        Phase::Armed if blockers.is_some() => {
            ("Armed · not ready", blockers.as_deref().unwrap_or_default())
        }
        Phase::Armed => (
            "Armed",
            "Stop playback first. Start uses the current cursor or punch loop.",
        ),
        Phase::Opening if take.beats_left() > 0 => (
            "Count-in",
            "Recording begins after the count. Cancel to stop before the take.",
        ),
        Phase::Opening => (
            "Opening input…",
            "Waiting for audio from the selected input.",
        ),
        Phase::Recording if cfg.length != Length::Manual => (
            "Recording",
            "Auto-stop after the final pass. Cancel keeps any saved WAVs on disk without placing clips.",
        ),
        Phase::Recording => (
            "Recording",
            "Stop to finalize the WAV. Cancel skips placement and keeps any saved audio.",
        ),
        Phase::Finalizing => (
            "Finalizing…",
            "Closing the input and checking the WAV. Wait for the writer before closing the project.",
        ),
        Phase::Ready if take.pass() > 1 => (
            "Takes saved",
            "Keep stacks all passes. Cancel leaves the WAVs on disk.",
        ),
        Phase::Ready => (
            "Take saved",
            "Keep adds an undoable clip. Cancel leaves the WAV on disk.",
        ),
        Phase::Unimportable => (
            "WAV saved · Not imported",
            take.import_error().unwrap_or("Cannot verify this WAV."),
        ),
    };
    let mut panel = el()
        .size(w, h)
        .fill(p.panel)
        .child(
            p.label(format!("Audio   /   {status}"), 19., 700., p.accent)
                .absolute(28. * u, 12. * u),
        )
        .child(
            p.label(hint, 14., 500., p.dim)
                .w((w - 56. * u).max(1.))
                .wrap()
                .max_lines(2)
                .help(hint.to_owned())
                .absolute(28. * u, 41. * u),
        )
        .child({
            let target = if take.track().is_some() {
                "Locked track"
            } else {
                "Target track"
            };
            p.label(format!("{target}   /   {name}"), 16., 650., p.accent)
                .w(390. * u)
                .truncate_middle()
                .help(name)
                .absolute(28. * u, 83. * u)
        })
        .child(
            p.label(position.clone(), 14., 550., p.dim)
                .w(390. * u)
                .truncate_middle()
                .help(position)
                .absolute(28. * u, 113. * u),
        )
        .child(
            p.label(
                "Audio monitoring off · 32-bit float · 64 MiB per WAV",
                13.,
                550.,
                p.dim,
            )
            .absolute(28. * u, 192. * u),
        );
    let action = primary(phase, offline, blockers.is_some(), cfg.length, take.pass());
    if let Some((key, label, handler)) = action {
        panel = panel.child(
            p.control(key, label, 162., true, handler)
                .absolute(28. * u, 146. * u),
        );
    }
    if phase == Phase::Unimportable
        && let Some(path) = take.path()
    {
        if let Some((index, total)) = take.recovery_file()
            && total > 1
        {
            panel = panel.child(
                p.control(
                    "rec-next-file",
                    &format!("{index}/{total}  ›"),
                    94.,
                    false,
                    |s| {
                        s.record.take.next_recovery_file();
                    },
                )
                .absolute(336. * u, 146. * u),
            );
        }
        let path = path.to_owned();
        panel = panel.child(
            p.control("rec-reveal", "Reveal WAV", 162., true, |_| {})
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if let Err(e) = tx.reveal_path(path.clone()) {
                        s.notice = format!("Reveal WAV: {e}");
                    }
                })
                .absolute(28. * u, 146. * u),
        );
    }
    if phase != Phase::Idle {
        let label = match phase {
            Phase::Armed => "Disarm",
            Phase::Unimportable => "Dismiss",
            _ => "Cancel",
        };
        panel = panel.child(
            p.control("rec-cancel", label, 124., false, cancel)
                .absolute(202. * u, 146. * u),
        );
    }
    let count_y = if stacked { 316. } else { 235. };
    let length_y = count_y + 42.;
    let length = match cfg.length {
        Length::Manual => "Length: Manual".to_owned(),
        Length::Bars(1) => "Length: 1 bar".to_owned(),
        Length::Bars(n) => format!("Length: {n} bars"),
        Length::PunchLoop => "Length: Punch loop".to_owned(),
    };
    let device = device_name(&s.record);
    let routes = routes(cfg);
    let count = match cfg.count_bars {
        1 => "Count-in: 1 bar",
        2 => "Count-in: 2 bars",
        _ => "Count-in: Off",
    };
    let click = if cfg.through_take {
        "Metronome: On"
    } else {
        "Metronome: Off"
    };
    let level = if cfg.volume == 0 {
        "Click muted".into()
    } else {
        format!("Level: {}%", cfg.volume)
    };
    if matches!(phase, Phase::Idle | Phase::Armed) && !offline && s.record.scan.is_none() {
        panel = panel.child(
            p.control(
                "rec-length",
                &format!("{length}  ›"),
                164.,
                cfg.length != Length::Manual,
                next_length,
            )
            .absolute(right * u, length_y * u),
        );
        panel = panel.child(
            p.label(
                "Length: manual → bars → loop punch. Use headphones.",
                11.,
                550.,
                p.dim,
            )
            .absolute(right * u, (length_y + 36.) * u),
        );
        if pass_limit(s) > 1 || cfg.passes > 1 {
            panel = panel.child(
                p.control(
                    "rec-passes",
                    &format!("Passes: {}  ›", cfg.passes),
                    122.,
                    cfg.passes > 1,
                    next_pass,
                )
                .absolute((right + 173.) * u, length_y * u),
            );
        }
        panel = panel.child(
            p.control("rec-scan", "Scan inputs", 105., false, scan)
                .absolute(28. * u, 225. * u),
        );
        if s.record.devices.is_empty() && !s.record.missing() {
            panel = panel.child(
                p.label(device, 13., 550., p.dim)
                    .absolute(145. * u, 230. * u),
            );
        } else {
            panel = panel.child(
                p.control("rec-device", &format!("{device}  ›"), 273., false, |s| {
                    s.record.next_device()
                })
                .absolute(141. * u, 225. * u),
            );
        }
        for (i, label) in routes.iter().enumerate() {
            panel = panel.child(
                p.control(
                    &format!("rec-input-{i}"),
                    label,
                    116.,
                    cfg.stereo == (i == 1),
                    move |s| s.record.settings.stereo = i == 1,
                )
                .absolute((28. + i as f32 * 124.) * u, 267. * u),
            );
        }
        panel = panel
            .child(
                p.control("rec-channel-down", "Ch −", 65., false, channel_down)
                    .absolute(276. * u, 267. * u),
            )
            .child(
                p.control("rec-channel-up", "Ch +", 65., false, channel_up)
                    .absolute(349. * u, 267. * u),
            )
            .child(
                p.label("Count-in", 13., 650., p.ink)
                    .absolute(right * u, (count_y + 5.) * u),
            );
        for (bars, key, label) in [
            (0, "rec-count-off", "Off"),
            (1, "rec-count", "1 bar"),
            (2, "rec-count-2", "2 bars"),
        ] {
            let selected = cfg.count_bars == bars;
            let state = if selected { "selected" } else { "not selected" };
            panel = panel.child(
                p.control(key, label, 55., selected, move |s| {
                    s.record.settings.count_bars = bars;
                })
                .label(format!("Count-in: {label}, {state}"))
                .absolute((right + 66. + bars as f32 * 59.) * u, count_y * u),
            );
        }
        panel = panel
            .child(
                p.control("rec-click", click, 138., cfg.through_take, |s| {
                    s.record.settings.through_take ^= true;
                })
                .absolute((right + 253.) * u, count_y * u),
            )
            .child(
                p.control("rec-level", &level, 88., false, |s| {
                    let volume = &mut s.record.settings.volume;
                    *volume = (*volume + 25) % 125;
                })
                .absolute((right + 303.) * u, length_y * u),
            );
    } else {
        let route = &routes[usize::from(cfg.stereo)];
        let summary = format!("{route}    /    {count}    /    {click}    /    {level}");
        panel = panel
            .child(
                p.label(device, 14., 600., p.dim)
                    .absolute(28. * u, 225. * u),
            )
            .child(
                p.label(summary, 14., 600., p.dim)
                    .w((w - 56. * u).max(1.))
                    .wrap()
                    .absolute(28. * u, 290. * u),
            );
    }
    if let Some(error) = take.click_error() {
        let reason = error.chars().take(36).collect::<String>();
        panel = panel.child(
            p.label(format!("Click muted: {reason}"), 13., 650., p.accent)
                .absolute(right * u, (310. + offset) * u),
        );
    }
    let width = (w - (right + 30.) * u).max(1.);
    let height = 106. * u;
    let meter_y = if stacked { 421. } else { 87. };
    let mut trace = Shape::new()
        .rect([0., 0., width, height], p.bg)
        .rect([0., (height - u) / 2., width, u], p.dim.alpha(0.85));
    if let Some((seconds, peaks)) = take.progress() {
        panel = panel.child(
            p.label(
                if phase == Phase::Opening && take.beats_left() > 0 {
                    format!("{} beats left", take.beats_left())
                } else {
                    format!("{seconds:.1} s")
                },
                14.,
                600.,
                p.ink,
            )
            .absolute(w - 146. * u, meter_y * u),
        );
        let step = width / peaks.len().max(64) as f32;
        let mut peak_max = 0.0_f32;
        for (i, peak) in peaks.iter().enumerate() {
            peak_max = peak_max.max(*peak);
            let bar = height * peak.clamp(0., 1.);
            if bar > 0. {
                trace = trace.rect(
                    [i as f32 * step, (height - bar) / 2., step.min(4. * u), bar],
                    p.accent,
                );
            }
        }
        let reading = if peaks.is_empty() {
            "Waiting for input…".to_owned()
        } else if peak_max == 0. {
            "Input peak · Silence".to_owned()
        } else {
            let db = 20. * peak_max.log10();
            let warning = if peak_max >= 1. {
                " · Full scale"
            } else if db >= -3. {
                " · Low headroom"
            } else {
                ""
            };
            format!("Peak {db:.1} dBFS{warning}")
        };
        panel = panel.child(
            p.label(reading, 13., 700., p.ink)
                .help("Highest input peak in the visible waveform. Lower input gain near 0 dBFS.")
                .absolute(right * u, meter_y * u),
        );
    } else {
        panel = panel.child(
            p.label("INPUT WAVEFORM", 11., 700., p.dim)
                .absolute(right * u, meter_y * u),
        );
    }
    panel = panel.child(
        canvas(trace.view_box(width, height))
            .size(width, height)
            .absolute(right * u, (if stacked { 448. } else { 116. }) * u),
    );
    if take.running() {
        panel = panel.child(
            p.label(
                format!("{length}    /    Pass {} of {}", take.pass(), cfg.passes),
                14.,
                600.,
                p.dim,
            )
            .absolute(right * u, (350. + offset) * u),
        );
    } else if let Some(detail) = take
        .path()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        panel = panel.child(
            p.label(detail, 13., 500., p.dim)
                .w(width)
                .truncate_middle()
                .help(detail.to_owned())
                .absolute(right * u, (350. + offset) * u),
        );
    }
    let midi = super::midiin::section(s, p, u);
    let panel = panel.child(if stacked {
        midi.absolute(0., offset * u)
    } else {
        midi
    });
    #[cfg(feature = "workspace-experimental")]
    let panel = {
        let timing_section = timing::section(s, p, u, w);
        panel.child(if stacked {
            timing_section.absolute(0., offset * u)
        } else {
            timing_section
        })
    };
    panel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_device_and_two_pass_setup_is_passive_at_minimum_width() -> anyhow::Result<()> {
        use crate::{Controller, Score};
        use rune::{Cx, Env, Runtime};

        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = Controller::create(&dir.path().join("Passes.rizz"))?;
        let mut s = Studio::new(Score::load(&project, true)?);
        s.layout = Default::default();
        s.paths.local = dir.path().join("profile");
        s.switch(Page::Arrange);
        s.song.ctl.set_loop(Some((960, 246_720)), true)?;
        let doc = s.song.doc().clone();
        // The controller stays null; supply a list instead of querying a driver.
        s.null = false;
        s.record.devices = ["a", "b"]
            .map(|id| InputDevice {
                id: id.into(),
                name: "Duplicate long interface name".into(),
            })
            .into();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 640., 400., 1.);
                el().size(640., 400.).child(inline(s, &p, 640.))
            },
            (640., 400.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        assert!(rt.find("arrange-rec-scan").is_some());
        assert!(rt.find("arrange-rec-passes").is_none());
        for key in [
            "device",
            "channel-up",
            "device",
            "route",
            "channel-up",
            "length",
            "passes",
        ] {
            let key = format!("arrange-rec-{key}");
            let (x, y) = rt.find(&key).expect("inline setup control");
            assert!(x < 640. && y < INLINE_HEIGHT);
            rt.click(&key);
            rt.frame(0.016);
        }
        let cfg = &rt.state.record.settings;
        assert_eq!(cfg.device.as_deref(), Some("b"));
        assert_eq!(cfg.channel, 1, "device change resets the first channel");
        assert!(cfg.stereo && cfg.length == Length::Bars(1));
        assert_eq!(cfg.passes, 2);
        rt.click("arrange-rec-punch");
        rt.frame(0.016);
        assert!(rt.state.record.settings.length == Length::PunchLoop);
        assert_eq!(rt.state.record.settings.passes, 2);
        // A 64-bar loop permits only two passes. Cycle rather than offering 3.
        rt.click("arrange-rec-passes");
        rt.frame(0.016);
        assert_eq!(rt.state.record.settings.passes, 1);
        rt.click("arrange-rec-passes");
        rt.frame(0.016);
        rt.click("arrange-rec-manual");
        rt.frame(0.016);
        assert!(rt.state.record.settings.length == Length::Manual);
        assert_eq!(rt.state.record.settings.passes, 1);
        assert!(rt.find("arrange-rec-passes").is_none());
        assert!(rt.find("arrange-rec-start").is_none());
        assert!(!rt.state.record.active() && rt.state.record.scan.is_none());
        assert!(rt.state.page == Page::Arrange);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn inline_record_stays_on_timeline_and_respects_null_controller() -> anyhow::Result<()> {
        use crate::{Controller, Score};
        use rune::{Cx, Env, Runtime};

        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = Controller::create(&dir.path().join("Inline.rizz"))?;
        let mut s = Studio::new(Score::load(&project, true)?);
        s.layout = Default::default();
        s.paths.local = dir.path().join("profile");
        s.switch(Page::Arrange);
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 640., 400., 1.);
                el().size(640., 400.)
                    .child(inline(s, &p, 640.).absolute(0., 0.))
                    .child(
                        p.arrangement(s, 640., 400. - INLINE_HEIGHT)
                            .absolute(0., INLINE_HEIGHT),
                    )
            },
            (640., 400.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        assert!(rt.find("arrangement").is_some());
        assert!(rt.find("arrange-rec-arm").is_none());
        assert!(rt.find("arrange-rec-scan").is_none());
        assert!(rt.find("arrange-rec-start").is_none());
        assert!(!rt.state.record.active() && rt.state.record.scan.is_none());

        // Advertise a live output to the UI only. Real Arm must reject the
        // null controller and must never fall through to Start or device scan.
        rt.state.null = false;
        rt.invalidate();
        rt.frame(0.016);
        assert!(rt.find("arrange-rec-arm").is_some());
        rt.click("arrange-rec-arm");
        rt.frame(0.016);
        assert!(
            rt.state.notice.contains("live audio device"),
            "{}",
            rt.state.notice
        );
        assert!(rt.state.page == Page::Arrange);
        assert!(rt.find("arrangement").is_some());
        assert!(rt.find("arrange-rec-start").is_none());
        assert!(!rt.state.record.active() && rt.state.record.scan.is_none());
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn configuring_a_bounded_take_does_not_arm_or_start() -> anyhow::Result<()> {
        use crate::{Controller, Score};
        use rune::{Env, Runtime};

        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = Controller::create(&dir.path().join("Setup.rizz"))?;
        let mut s = Studio::new(Score::load(&project, true)?);
        s.layout = Default::default();
        s.paths.local = dir.path().join("profile");
        s.switch(Page::Record);
        // Expose setup controls only; never request an input or arm the controller.
        s.null = false;
        s.record.settings.length = Length::Manual;
        let mut rt = Runtime::new(s, crate::view, (1440., 1100.), Env::new(true, 1.));
        rt.frame(0.016);
        assert!(rt.find("rec-passes").is_none());
        rt.click("rec-length");
        rt.frame(0.016);
        assert!(rt.find("rec-passes").is_some());
        let click = rt.state.record.settings.through_take;
        for (key, expected) in [
            ("rec-count-off", 0),
            ("rec-count-2", 2),
            ("rec-count-2", 2),
            ("rec-count", 1),
            ("rec-count-off", 0),
        ] {
            rt.click(key);
            rt.frame(0.016);
            assert_eq!(rt.state.record.settings.count_bars, expected);
            assert_eq!(rt.state.record.settings.through_take, click);
            assert!(rt.find("rec-passes").is_some());
        }
        assert!(rt.find("rec-arm").is_some());
        assert!(rt.find("rec-start").is_none());
        assert!(!rt.state.record.active());
        Ok(())
    }

    #[test]
    fn rescan_tracks_the_id_even_with_duplicate_names_and_removal() {
        let device = |id: &str| InputDevice {
            id: id.into(),
            name: "Mic".into(),
        };
        let mut state = State {
            devices: vec![device("a"), device("b")],
            ..State::default()
        };
        state.next_device();
        state.settings.channel = 3;
        state.devices.reverse();
        assert_eq!(state.selected(), Some(1));
        state.devices.pop();
        assert!(state.missing());
        assert_eq!(state.settings.device.as_deref(), Some("a"));
        state.next_device();
        assert!(state.settings.device.is_none());
        assert_eq!(state.settings.channel, 0);
    }
}
