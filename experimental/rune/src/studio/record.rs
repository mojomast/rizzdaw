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
#[path = "record/offset.rs"]
mod offset;
#[cfg(feature = "workspace-experimental")]
#[path = "record/timing.rs"]
mod timing;

/// Restore the user-local future-take offset preference into capture settings.
/// Never reads or changes the project document or any take/media file.
pub(crate) fn restore_offset(s: &mut Studio) {
    s.record.settings.offset_ms = offset::load(&s.paths.local);
}

/// Persist the replacement future-take offset during an explicit Apply. The
/// caller mutates settings only after this succeeds.
#[cfg_attr(not(feature = "workspace-experimental"), allow(dead_code))]
pub(super) fn save_offset(dir: &std::path::Path, offset_ms: i32) -> Result<(), String> {
    offset::save(dir, offset_ms)
}

#[derive(Default)]
pub struct State {
    take: Capture,
    settings: Settings,
    devices: Vec<InputDevice>,
    scan: Option<JoinHandle<Result<Vec<InputDevice>, String>>>,
    #[cfg(feature = "workspace-experimental")]
    timing: timing::State,
    #[cfg(feature = "workspace-experimental")]
    generation: u64,
    #[cfg(feature = "workspace-experimental")]
    punch: Option<(f64, f64)>,
}

impl State {
    /// Shared header identity: a new audio arm or MIDI take can reuse the
    /// same device, track, start tick and unchanged document revision.
    #[cfg(feature = "workspace-experimental")]
    pub(super) fn next_capture(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    fn next_length(&mut self) {
        let cfg = &mut self.settings;
        cfg.length = match cfg.length {
            Length::Manual => Length::Bars(1),
            Length::Bars(n) if n < MAX_BARS => Length::Bars(n * 2),
            Length::Bars(_) => Length::PunchLoop,
            Length::PunchLoop => Length::Manual,
        };
        self.settings.passes = self.settings.passes.min(self.pass_limit());
    }

    fn pass_limit(&self) -> u16 {
        match self.settings.length {
            Length::Manual => 1,
            Length::Bars(n) => (MAX_BARS / n).min(MAX_PASSES),
            Length::PunchLoop => MAX_PASSES,
        }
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

fn arm(s: &mut Studio) {
    let Some(target) = s.song.doc().tracks().get(s.track).map(|t| t.id()) else {
        s.notice = "Select a track first".into();
        return;
    };
    s.notice = match s.record.take.arm(&mut s.song.ctl, target) {
        Ok(()) => {
            #[cfg(feature = "workspace-experimental")]
            {
                s.record.next_capture();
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
    if let Some(reason) = input_blockers(s) {
        s.notice = reason;
        return;
    }
    s.notice = match s
        .record
        .take
        .start_configured(&mut s.song.ctl, s.record.settings.clone())
    {
        Ok(()) => {
            #[cfg(feature = "workspace-experimental")]
            {
                s.record.punch = header::configured_punch(s);
            }
            if s.record.settings.length == Length::Manual {
                "Input requested · Return to Record to stop".into()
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
        if !s.midiin.active() {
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
            "Recording not imported · Open Record to review saved WAVs".into()
        } else {
            format!("Recording: {e:#}")
        };
    } else if s.record.take.running() {
        tx.wake_after(Duration::from_millis(75));
    } else if s.record.take.phase() == Phase::Ready {
        s.notice = format!(
            "{} audio pass(es) saved · Commit or cancel in Record",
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
    let tracks = s.song.doc().tracks();
    let index = match take.track() {
        Some(id) => tracks.iter().position(|t| t.id() == id),
        None => Some(s.track),
    };
    let name = index
        .and_then(|i| {
            tracks.get(i).map(|t| {
                format!(
                    "{:02}    {}",
                    i + 1,
                    t.name().chars().take(28).collect::<String>()
                )
            })
        })
        .unwrap_or_else(|| "No target track".into());
    let cfg = &s.record.settings;
    let position = if let Some(tick) = take.tick() {
        format!("Start    /    tick {tick}")
    } else if cfg.length == Length::PunchLoop {
        s.song.doc().loop_range().map_or_else(
            || "Set a loop range in Arrange".to_owned(),
            |(a, b)| format!("Punch    /    ticks {} – {}", a.get(), b.get()),
        )
    } else {
        format!("Start    /    tick {}", s.position)
    };
    let blockers = input_blockers(s);
    let (status, hint) = match phase {
        Phase::Idle if offline => (
            "Input unavailable",
            "Recording requires live audio. Check your device and open Studio without null audio.",
        ),
        Phase::Idle => (
            "Standby",
            "Select the destination in Arrange. Arm reserves the track without opening the microphone.",
        ),
        Phase::Armed if blockers.is_some() => (
            "Armed · input unavailable",
            blockers.as_deref().unwrap_or_default(),
        ),
        Phase::Armed => (
            "Armed",
            "Stop playback and position the playhead. Click uses the default output. Use headphones to avoid bleed.",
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
            "Commit stacks all passes in one undo step. The last pass plays until you choose a comp.",
        ),
        Phase::Ready => (
            "Take saved",
            "Commit adds one undoable clip to the armed track. Cancel leaves the WAV on disk.",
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
            p.label("Record audio", 23., 700., p.accent)
                .absolute(28. * u, 22. * u),
        )
        .child(
            p.label(hint, 14., 500., p.dim)
                .w((w - 56. * u).max(1.))
                .wrap()
                .max_lines(2)
                .help(hint.to_owned())
                .absolute(28. * u, 62. * u),
        )
        .child(
            p.label("DESTINATION", 11., 700., p.dim)
                .absolute(28. * u, 111. * u),
        )
        .child(
            p.label(name, 16., 650., p.accent)
                .absolute(28. * u, 137. * u),
        )
        .child(
            p.label(position, 14., 550., p.dim)
                .absolute(28. * u, 172. * u),
        )
        .child(
            p.label(
                "32-BIT FLOAT    /    NO MONITORING    /    64 MiB PER WAV",
                11.,
                700.,
                p.dim,
            )
            .absolute(28. * u, 216. * u),
        )
        .child(
            p.label(status, 20., 700., p.accent)
                .absolute(right * u, (109. + offset) * u),
        );
    let length = match cfg.length {
        Length::Manual => "Length: Manual".to_owned(),
        Length::Bars(1) => "Length: 1 bar".to_owned(),
        Length::Bars(n) => format!("Length: {n} bars"),
        Length::PunchLoop => "Punch loop range".to_owned(),
    };
    let device = match s.record.selected() {
        Some(i) => format!(
            "{} · {}",
            i + 1,
            s.record.devices[i]
                .name
                .chars()
                .take(24)
                .collect::<String>()
        ),
        None if cfg.device.is_some() => "Missing input".into(),
        None => "System default input".into(),
    };
    let first = cfg.channel + 1;
    let routes = [
        format!("Mono {first}"),
        format!("Stereo {first} + {}", first + 1),
    ];
    let count = match cfg.count_bars {
        1 => "Count-in: 1 bar",
        2 => "Count-in: 2 bars",
        _ => "Count-in: Off",
    };
    let click = if cfg.through_take {
        "Take click: On"
    } else {
        "Take click: Off"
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
                |s| s.record.next_length(),
            )
            .absolute(right * u, (344. + offset) * u),
        );
        if s.record.pass_limit() > 1 {
            panel = panel.child(
                p.control(
                    "rec-passes",
                    &format!("Passes: {}  ›", cfg.passes),
                    122.,
                    cfg.passes > 1,
                    |s| {
                        let limit = s.record.pass_limit();
                        s.record.settings.passes = s.record.settings.passes % limit + 1;
                    },
                )
                .absolute((right + 173.) * u, (344. + offset) * u),
            );
        }
        panel = panel.child(
            p.control("rec-scan", "Scan inputs", 105., false, scan)
                .absolute(28. * u, 242. * u),
        );
        if s.record.devices.is_empty() && !s.record.missing() {
            panel = panel.child(
                p.label(device, 13., 550., p.dim)
                    .absolute(145. * u, 247. * u),
            );
        } else {
            panel = panel.child(
                p.control("rec-device", &format!("{device}  ›"), 273., false, |s| {
                    s.record.next_device()
                })
                .absolute(141. * u, 242. * u),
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
                .absolute((28. + i as f32 * 124.) * u, 284. * u),
            );
        }
        panel = panel
            .child(
                p.control("rec-channel-down", "Ch −", 65., false, |s| {
                    let ch = &mut s.record.settings.channel;
                    *ch = ch.saturating_sub(1);
                })
                .absolute(276. * u, 284. * u),
            )
            .child(
                p.control("rec-channel-up", "Ch +", 65., false, |s| {
                    let ch = &mut s.record.settings.channel;
                    *ch = (*ch + 1).min(63);
                })
                .absolute(349. * u, 284. * u),
            )
            .child(
                p.control("rec-count", count, 140., cfg.count_bars != 0, |s| {
                    let bars = &mut s.record.settings.count_bars;
                    *bars = (*bars + 1) % 3;
                })
                .absolute(right * u, (284. + offset) * u),
            )
            .child(
                p.control("rec-click", click, 130., cfg.through_take, |s| {
                    s.record.settings.through_take ^= true;
                })
                .absolute((right + 148.) * u, (284. + offset) * u),
            )
            .child(
                p.control("rec-level", &level, 105., false, |s| {
                    let volume = &mut s.record.settings.volume;
                    *volume = (*volume + 25) % 125;
                })
                .absolute((right + 286.) * u, (284. + offset) * u),
            );
    } else {
        let route = &routes[usize::from(cfg.stereo)];
        let summary = format!("{route}    /    {count}    /    {click}    /    {level}");
        panel = panel
            .child(
                p.label(device, 14., 600., p.dim)
                    .absolute(28. * u, 242. * u),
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
                .absolute(right * u, (316. + offset) * u),
        );
    }
    let width = (w - (right + 30.) * u).max(1.);
    let height = 115. * u;
    let mut trace = Shape::new()
        .rect([0., 0., width, height], p.bg)
        .rect([0., height / 2., width, 1.], p.dim.alpha(0.35));
    if let Some((seconds, peaks)) = take.progress() {
        panel = panel.child(
            p.label(
                if phase == Phase::Opening && take.beats_left() > 0 {
                    format!("{} beats left", take.beats_left())
                } else {
                    format!("{seconds:.1} s")
                },
                16.,
                600.,
                p.dim,
            )
            .absolute(w - 158. * u, (112. + offset) * u),
        );
        let step = width / peaks.len().max(64) as f32;
        for (i, peak) in peaks.iter().enumerate() {
            let bar = height * peak.clamp(0., 1.);
            if bar > 0. {
                trace = trace.rect(
                    [i as f32 * step, (height - bar) / 2., step.min(4. * u), bar],
                    p.accent,
                );
            }
        }
    }
    panel = panel.child(
        canvas(trace.view_box(width, height))
            .size(width, height)
            .absolute(right * u, (153. + offset) * u),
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
    type Action = (&'static str, &'static str, fn(&mut Studio));
    let action: Option<Action> = match phase {
        Phase::Idle if !offline => Some(("rec-arm", "Arm track", arm)),
        Phase::Armed if blockers.is_none() => Some(("rec-start", "Start recording", start)),
        Phase::Recording if cfg.length == Length::Manual => {
            Some(("rec-stop", "Stop recording", |s| s.record.take.stop()))
        }
        Phase::Ready if take.pass() > 1 => Some(("rec-commit", "Commit takes", commit)),
        Phase::Ready => Some(("rec-commit", "Commit take", commit)),
        _ => None,
    };
    if let Some((key, label, handler)) = action {
        panel = panel.child(
            p.control(key, label, 162., true, handler)
                .absolute(28. * u, 344. * u),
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
                .absolute(336. * u, 344. * u),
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
                .absolute(28. * u, 344. * u),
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
                .absolute(202. * u, 344. * u),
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
