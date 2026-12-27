//! Arrangement-only controls over the existing factory catalogue and preview.

use super::{
    Collection, El, Palette, Preset, State, Studio, Tx, audition, bank_label, banks, choose_bank,
    choose_collection, el, toggle_auto, toggle_favourite,
};

pub(super) const OUTPUT_OFF: &str = "Output off · Settings → Retry output";

// A review is single-use. Never retarget an old button by looking up the
// current lane number, preset title or the shared preview's cache key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Replacement {
    session: rizz_core::ProjectId,
    revision: u64,
    generation: u64,
    track: rizz_core::TrackId,
    preset: &'static str,
}

impl Replacement {
    fn capture(s: &Studio, preset: &'static str) -> Result<Self, &'static str> {
        if !crate::timeline_tools::sounds_visible(s) {
            return Err("Open Sounds in Arrange");
        }
        if let Some(reason) = super::edit_block(s) {
            return Err(reason);
        }
        let track = super::playable(s).ok_or("Select an enabled, unfrozen live Forge track")?;
        if s.song.ctl.track_locked(track.id()).unwrap_or(true) {
            return Err("Unlock the selected track first");
        }
        if track
            .devices()
            .iter()
            .any(|d| matches!(d.kind(), rizz_core::DeviceKind::Clap { .. }))
        {
            return Err("Choose a live Forge track without external plugins");
        }
        if s.midiin.monitor || super::held_notes(s).is_some() {
            return Err("Release notes and turn off MIDI monitoring first");
        }
        Ok(Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            generation: s.browser.sounds.generation,
            track: track.id(),
            preset,
        })
    }

    fn current(self, s: &Studio) -> bool {
        Self::capture(s, self.preset) == Ok(self) && s.browser.sounds.is_current(self.preset)
    }

    pub(super) fn valid(self, s: &Studio) -> bool {
        s.browser.sounds.review.get() == Some(self) && self.current(s)
    }

    fn request(self, s: &mut Studio, tx: &mut Tx) {
        if tx.key_repeat() || s.browser.sounds.review.get().is_some() || !self.current(s) {
            return;
        }
        super::stop(s);
        s.browser.sounds.review.set(Some(Self {
            generation: s.browser.sounds.generation,
            ..self
        }));
        tx.focus_when_shown("sounds-replace-cancel", true);
        tx.instant();
    }

    pub(super) fn finish(self, s: &mut Studio, tx: &mut Tx, confirm: bool) {
        if tx.key_repeat() || s.browser.sounds.review.get() != Some(self) {
            return;
        }
        s.browser.sounds.review.set(None);
        if confirm && self.current(s) {
            s.run(|ctl| {
                anyhow::ensure!(
                    ctl.document_revision() == self.revision,
                    "Track changed · review again"
                );
                ctl.assign_live_preset(self.track, self.preset)
            });
            if s.notice.is_empty() {
                s.browser.sounds.remember(self.preset);
                s.notice = if self.revision == s.song.ctl.document_revision() {
                    format!("{} is already on this track", self.preset)
                } else {
                    format!(
                        "Track {:02} · {} · MIDI kept · Undo restores the previous sound",
                        s.track + 1,
                        self.preset
                    )
                };
            }
        }
        super::focus_selection(s, tx);
    }

    pub(super) fn view(self, s: &Studio, p: &Palette, width: f32, height: f32) -> El {
        let u = p.scale;
        let track = &s.song.doc().tracks()[s.track];
        let name = rizzdaw_rune::controller::forge::instrument_name(track).unwrap_or_default();
        let target = format!("Track {:02} · {}", s.track + 1, track.name());
        let change = format!("{} → {}", name, self.preset);
        let question = format!("Replace the sound on {target}? {change}");
        let inner = (width - 24.).min(536.);
        let x = (width - inner) * 0.5;
        let y = (height - 136.) * 0.5;
        let mut panel = el()
            .role("group")
            .label(&question)
            .size(width * u, height * u)
            .on_key_preview(move |s: &mut Studio, event, tx| {
                if event.key == rune::Key::Escape && event.mods.is_empty() {
                    self.finish(s, tx, false);
                    return true;
                }
                false
            });
        for (key, text, size, ink, offset) in [
            (
                "sounds-replace-title",
                "Replace instrument?".to_owned(),
                14.,
                p.tokens.warning,
                0.,
            ),
            ("sounds-replace-target", target, 16., p.ink, 22.),
            ("sounds-replace-change", change, 14., p.accent, 46.),
            (
                "sounds-replace-impact",
                "Patch and macro values may change. MIDI stays. Undo restores the previous sound."
                    .to_owned(),
                12.,
                p.dim,
                69.,
            ),
        ] {
            panel = panel.child(
                p.label(&text, size, 600., ink)
                    .key(key)
                    .help(text)
                    .max_lines(1)
                    .truncate_middle()
                    .size(inner * u, 21. * u)
                    .absolute(x * u, (y + offset) * u),
            );
        }
        panel
            .child(
                p.control("sounds-replace-cancel", "Cancel", 88., false, |_| {})
                    .on_press(move |s: &mut Studio, tx: &mut Tx| self.finish(s, tx, false))
                    .press_on_return()
                    .absolute(x * u, (y + 100.) * u),
            )
            .child(
                p.control("sounds-replace-confirm", "Replace", 106., false, |_| {})
                    .label(question)
                    .border(u, p.tokens.warning)
                    .on_press(move |s: &mut Studio, tx: &mut Tx| self.finish(s, tx, true))
                    .press_on_return()
                    .absolute((x + inner - 106.) * u, (y + 100.) * u),
            )
    }
}

pub(super) fn replace_button(s: &Studio, p: &Palette, preset: &'static str) -> El {
    let request = Replacement::capture(s, preset);
    let label = match request {
        Ok(_) => format!(
            "Review replacing the sound on track {:02} · {} with {preset}",
            s.track + 1,
            s.song.doc().tracks()[s.track].name()
        ),
        Err(reason) => format!("Replace unavailable · {reason}"),
    };
    p.text_button(
        "sounds-replace",
        "Replace…",
        82.,
        false,
        request.is_ok(),
        |_| {},
    )
    .label(&label)
    .help(label)
    .on_press(move |s: &mut Studio, tx: &mut Tx| {
        if let Ok(request) = request {
            request.request(s, tx);
        }
    })
    .press_on_return()
    .h(26. * p.scale)
}

pub(super) fn filters(sounds: &State, p: &Palette, width: f32) -> (El, f32) {
    let u = p.scale;
    let categories = banks();
    let wide = width >= 800.;
    let compact = width < 580.;
    let span = if wide {
        width - 16.
    } else if compact {
        120.
    } else {
        246.
    };
    let mut strip = el().size(span * u, 26. * u).absolute(8. * u, 35. * u);
    if wide {
        let step = (span - 172.) / (categories.len() + 1) as f32;
        for (index, bank) in std::iter::once("").chain(categories).enumerate() {
            let label = bank_label(bank);
            strip = strip.child(
                p.control(
                    &format!("sounds-bank-{}", label.to_ascii_lowercase()),
                    if bank == "Supersaw" && step < 78. {
                        "Saw"
                    } else {
                        label
                    },
                    step - 4.,
                    sounds.bank == bank,
                    move |s| choose_bank(s, bank),
                )
                .label(if bank.is_empty() {
                    "All categories"
                } else {
                    bank
                })
                .role("radio")
                .checked(sounds.bank == bank)
                .press_on_return()
                .h(26. * u)
                .absolute(index as f32 * step * u, 0.),
            );
        }
    } else {
        let index = categories
            .iter()
            .position(|&bank| bank == sounds.bank)
            .map_or(0, |i| i + 1);
        let next = categories.get(index).copied().unwrap_or("");
        let bank = bank_label(sounds.bank);
        strip = strip.child(
            p.control(
                "sounds-bank",
                if compact && bank == "Supersaw" {
                    "Saw"
                } else {
                    bank
                },
                if compact { 60. } else { 70. },
                !sounds.bank.is_empty(),
                move |s| choose_bank(s, next),
            )
            .label(format!("Category: {bank}. Next: {}", bank_label(next)))
            .help(format!("Next category: {}", bank_label(next)))
            .press_on_return()
            .h(26. * u)
            .absolute(0., 0.),
        );
    }
    if compact {
        let (label, next, help) = match sounds.collection {
            Collection::Library => ("Library", Collection::Favourites, "Show favourites"),
            Collection::Favourites => ("★ Favs", Collection::Recent, "Show recent sounds"),
            Collection::Recent => ("Recent", Collection::Library, "Show library"),
        };
        strip = strip.child(
            p.control(
                "sounds-collection",
                label,
                56.,
                sounds.collection != Collection::Library,
                move |s| choose_collection(s, next),
            )
            .label(format!("Collection: {label}. {help}"))
            .help(help)
            .press_on_return()
            .h(26. * u)
            .absolute(64. * u, 0.),
        );
    } else {
        strip = strip.child(collections(sounds, p).absolute((span - 166.) * u, 0.));
    }
    (strip, span)
}

pub(super) fn collections(sounds: &State, p: &Palette) -> El {
    let u = p.scale;
    let mut strip = el().size(166. * u, 26. * u);
    for (key, label, collection, offset, size, help) in [
        (
            "sounds-favourites",
            "Favourites",
            Collection::Favourites,
            0.,
            92.,
            "Show only sounds starred this session",
        ),
        (
            "sounds-recent",
            "Recent",
            Collection::Recent,
            96.,
            70.,
            "Last 24 sounds previewed or added · reopen to refresh order",
        ),
    ] {
        let active = sounds.collection == collection;
        strip = strip.child(
            p.control(key, label, size, active, move |s| {
                choose_collection(
                    s,
                    if active {
                        Collection::Library
                    } else {
                        collection
                    },
                );
            })
            .role("switch")
            .checked(active)
            .help(if active {
                "Return to the library, keeping category and search"
            } else {
                help
            })
            .press_on_return()
            .h(26. * u)
            .absolute(offset * u, 0.),
        );
    }
    strip
}

// The ordinary Browser slider persists the query and resets its scroll position.
// Share just the preview gain here, leaving the Browser's other state alone.
fn volume(s: &Studio, p: &Palette, width: f32) -> El {
    let u = p.scale;
    let gain = s.browser.preview.volume();
    let percent = (gain * 100.).round();
    let caption = if width >= 140. {
        "Preview volume"
    } else if width >= 100. {
        "Preview"
    } else {
        "Vol"
    };
    let ink = if gain == 0. { p.tokens.warning } else { p.ink };
    el().key("sounds-volume")
        .role("slider")
        .label("Preview volume")
        .range_value(f64::from(percent), 0., 100.)
        .a11y_value(format!("{percent}%"))
        .help("Preview volume · V on a sound · drag or use arrows · Home mutes · End sets 100% · X stops and returns to the preset")
        .focusable(true)
        .focus_ring(2., 1., p.accent)
        .size(width * u, 22. * u)
        .fill(p.grid)
        .radius(3. * u)
        .on_step(|s: &mut Studio, delta, tx| {
            let preview = &mut s.browser.preview;
            preview.set_volume(preview.volume() + delta as f32 * 0.05);
            tx.instant();
        })
        .on_step_limit(|s: &mut Studio, end, tx| {
            s.browser.preview.set_volume(if end { 1. } else { 0. });
            tx.instant();
        })
        .on_set_value(|s: &mut Studio, value, tx| {
            if value.is_finite() {
                s.browser
                    .preview
                    .set_volume((value.clamp(0., 100.) / 100.) as f32);
                tx.instant();
            }
        })
        .on_drag(|s: &mut Studio, d: &mut rune::Drag, tx: &mut Tx| {
            if d.phase == rune::Phase::Down {
                d.data = s.browser.preview.volume();
            }
            let value = if d.cancelled() {
                d.data
            } else {
                d.x / d.w.max(1.)
            };
            s.browser.preview.set_volume(value);
            tx.instant();
        })
        .child(
            p.label(format!("{caption} {percent}%"), 11., 550., ink)
                .size((width - 10.) * u, 16. * u)
                .max_lines(1)
                .truncate()
                .absolute(6. * u, 2. * u),
        )
        .child(
            el().size(width * gain * u, 3. * u)
                .fill(p.accent)
                .absolute(0., 19. * u),
        )
}

pub(super) fn stop_button(p: &Palette, active: bool) -> El {
    p.control("sounds-stop", "Stop", 50., active, |_| {})
        .on_press(super::stop_and_return)
        .label("Stop preview and return to the selected preset")
        .help("X stops the preview and returns to the preset. Track monitoring continues.")
        .press_on_return()
        .h(26. * p.scale)
}

pub(super) fn footer(
    s: &Studio,
    p: &Palette,
    inner: f32,
    row: &'static Preset,
    status: Option<String>,
    active: bool,
) -> El {
    let u = p.scale;
    let sounds = &s.browser.sounds;
    let name = row.name;
    let favourite = sounds.favourites.contains(name);
    let auto = !sounds.manual;
    // The split view has its own status line and keeps Stop by the preview.
    let split = status.is_none();
    let wide = inner >= 600. || (split && inner >= 440.);
    let compact = inner < 356.;
    let star = match (wide, favourite) {
        (true, true) => "★ Favourite",
        (true, false) => "☆ Favourite",
        (false, true) => "★",
        (false, false) => "☆",
    };
    let star_width = if wide { 96. } else { 30. };
    let height = if split { 26. } else { 22. };
    let (mode_width, play_width) = if split {
        (112., 70.)
    } else if compact {
        (54., 64.)
    } else {
        (60., 70.)
    };
    let stop_space = if split { 58. } else { 0. };
    let volume_width = if split {
        // Reserve the full mode label in both states so toggling never moves Preview.
        (inner - star_width - mode_width - play_width - stop_space - 16.).min(240.)
    } else if wide {
        166.
    } else if (306.0..356.0).contains(&inner) {
        // From 322 points include the 76-point status. Grow the gain
        // slider before expanding the transport labels at 372 points.
        (inner - star_width - mode_width - play_width - 20. - 76.).min(100.)
    } else if compact {
        // Leave four points between controls even at the 240-point panel floor.
        (inner - star_width - mode_width - play_width - 12.).min(100.)
    } else {
        100.
    };
    let volume_x = inner - volume_width;
    let play_x = volume_x - play_width - stop_space - 4.;
    let mode_x = play_x - mode_width - 4.;
    let mut footer = el().size(inner * u, height * u).child(
        p.control("sounds-favourite", star, star_width, favourite, |_| {})
            .role("switch")
            .label(format!("Favourite {name} this session"))
            .checked(favourite)
            .help(format!("Toggle favourite for {name} · F on a sound"))
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if s.browser.sounds.is_current(name) {
                    toggle_favourite(s, name, tx);
                }
            })
            .press_on_return()
            .h(height * u)
            .absolute(0., 0.),
    );
    let available = mode_x - star_width - 12.;
    if let Some(status) = status
        && available >= 76.
    {
        let recording = s.performance_take.recording() || s.midiin.input.recording();
        let offline = !crate::preview_allowed(s);
        let selected = s.browser.selected_path.is_none() && s.browser.selected_forge == Some(name);
        let status = if offline
            && !selected
            && !recording
            && !s.record.active()
            && !s.midiin.active()
            && super::activity(s).is_none()
        {
            format!("Output off · {status} · Settings → Retry output")
        } else {
            status
        };
        footer = footer.child(
            p.label(
                &status,
                11.,
                540.,
                if recording {
                    p.tokens.danger
                } else if offline {
                    p.tokens.warning
                } else {
                    p.dim
                },
            )
            .key("sounds-status")
            .help(status)
            .max_lines(1)
            .truncate()
            .size(available * u, 16. * u)
            .absolute((star_width + 6.) * u, 3. * u),
        );
    }
    footer = footer
        .child(
            p.control(
                "sounds-auto",
                match (split, auto) {
                    (true, true) => "Auto preview",
                    (true, false) => "Manual preview",
                    (false, true) => "Auto",
                    (false, false) => "Manual",
                },
                mode_width,
                auto,
                toggle_auto,
            )
            .role("switch")
            .label("Automatically preview when browsing sounds")
            .checked(auto)
            .help(
                "M on a sound switches modes. Auto previews selections. Manual stops the preview and browses silently.",
            )
            .press_on_return()
            .h(height * u)
            .absolute(mode_x * u, 0.),
        )
        .child(
            p.control("sounds-preview", "Preview", play_width, false, |_| {})
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if !tx.key_repeat() && s.browser.sounds.is_current(name) {
                    audition(s, row);
                }
            })
            .label(format!("Preview {name}"))
            .help(if crate::preview_allowed(s) {
                format!("Preview {name} · Enter on a sound · X stops the preview")
            } else {
                format!("Preview {name} · {OUTPUT_OFF}")
            })
            .press_on_return()
            .h(height * u)
            .absolute(play_x * u, 0.),
        );
    if split {
        footer = footer.child(stop_button(p, active).absolute((volume_x - stop_space) * u, 0.));
    }
    footer.child(volume(s, p, volume_width).absolute(volume_x * u, (height - 22.) * 0.5 * u))
}
