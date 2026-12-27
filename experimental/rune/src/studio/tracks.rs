//! Track directory and non-destructive management actions.
use super::{Controller, Palette, Studio};
use rizz_core::{Document, Rgb, TrackId};
use rizz_engine::mix::Role;
use rune::{Color, El, TextEdit, TextStyle, el, text_input};
use std::sync::{Arc, Weak};

/// Shared Interface chooser and command palette use the same transactions.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Create {
    Audio,
    Forge,
    Drums,
    #[cfg(feature = "manifold-experimental")]
    Strings,
}

pub(super) fn can_create(s: &mut Studio) -> bool {
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    if crate::grain_panel::print_pending(s) {
        s.notice = "Wait for the Grains print before adding a track".into();
        return false;
    }
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    if s.grain_preview_edited() {
        s.notice = "Grains · print or discard your preview before adding a track".into();
        return false;
    }
    if s.automation.active() {
        s.notice = "Finish or discard the automation pass first".into();
        return false;
    }
    #[cfg(feature = "workspace-experimental")]
    if crate::workspace::active(s) && crate::forge::pending(s) {
        // The ordinary Forge guard reveals the full Devices page. Keep the
        // docked draft and its selection intact instead.
        s.notice = "Finish the Forge edit before adding a track".into();
        return false;
    }
    #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
    if crate::native_part::discovery::busy(s) {
        s.notice = "Finish the Strings edit or print before adding a track".into();
        return false;
    }
    crate::forge::can_add_track(s)
}

/// Select the actual new track or clip. Studio::switch routes Notes and
/// Drums into Compose when mounted, and to the normal pages otherwise.
pub(crate) fn create(s: &mut Studio, kind: Create) {
    match kind {
        Create::Drums => crate::drums::create(s),
        #[cfg(feature = "manifold-experimental")]
        Create::Strings => crate::native_part::add(s),
        Create::Audio | Create::Forge => {
            if !can_create(s) {
                return;
            }
            let mut added = None;
            s.run(|ctl| {
                added = Some(if kind == Create::Forge {
                    ctl.add_forge_track("Gold Finch")?
                } else {
                    let number = ctl.project().tracks().len() + 1;
                    ctl.add_track(&format!("Audio {number}"))?
                });
                Ok(())
            });
            let Some(index) =
                added.and_then(|id| s.song.doc().tracks().iter().position(|t| t.id() == id))
            else {
                return;
            };
            crate::forge::track_added(s);
            if kind == Create::Forge {
                s.select_clip(index, 0);
                s.switch(crate::Page::Notes);
                s.forge.open = true;
                s.notice =
                    "Forge · 4 bars · play A W S E D F T G Y H U J K · Browser for presets".into();
            } else {
                s.select_track(index);
            }
            s.reveal_track();
        }
    }
}

#[derive(Default)]
pub struct State {
    target: Option<TrackId>,
    snapshot: Weak<Document>,
    name: TextEdit,
}

fn choose(s: &mut Studio, id: TrackId) {
    if let Some(i) = s.song.doc().tracks().iter().position(|t| t.id() == id) {
        s.tracks = State::default();
        s.select_track(i);
        s.first = s
            .first
            .min(i)
            .max((i + 1).saturating_sub(s.visible_rows.get()));
    }
}

fn guarded<F: Fn(&mut Controller) -> anyhow::Result<()> + 'static>(
    s: &Studio,
    action: F,
) -> impl Fn(&mut Studio) + use<F> {
    let doc = s.song.doc().clone();
    let index = s.track;
    move |s| {
        let same = index == s.track;
        s.run(|c| {
            anyhow::ensure!(
                same && Arc::ptr_eq(&doc, c.project()),
                "Tracks changed; choose again"
            );
            anyhow::ensure!(
                !c.undo_stack().in_gesture(),
                "Finish the current gesture first"
            );
            action(c)
        });
        if !Arc::ptr_eq(&doc, s.song.doc()) {
            s.tracks = State::default();
            s.first = s
                .first
                .min(s.track)
                .max((s.track + 1).saturating_sub(s.visible_rows.get()));
        }
    }
}

pub(super) fn begin_rename(s: &mut Studio, id: TrackId) {
    if let Some(t) = s.song.doc().tracks().get(s.track).filter(|t| t.id() == id)
        && s.song.ctl.track_locked(id).is_ok_and(|locked| !locked)
        && !rizz_engine::freeze::is_frozen(t)
    {
        let mut name = TextEdit::new(t.name());
        name.set_selection(0, t.name().len());
        s.tracks = State {
            target: Some(id),
            snapshot: Arc::downgrade(s.song.doc()),
            name,
        };
    }
}

fn rename(s: &mut Studio) {
    let Some(id) = s.tracks.target else { return };
    if s.song
        .doc()
        .tracks()
        .get(s.track)
        .is_none_or(|t| t.id() != id)
        || !s.tracks.snapshot.ptr_eq(&Arc::downgrade(s.song.doc()))
    {
        s.tracks = State::default();
        s.notice = "Track changed; choose Rename again".into();
        return;
    }
    let name = s.tracks.name.text.clone();
    s.run(|c| c.rename_track(id, &name));
    if s.notice.is_empty() {
        s.tracks = State::default();
    }
}

fn short(name: &str) -> String {
    let mut chars = name.chars();
    let mut title: String = chars.by_ref().take(19).collect();
    if chars.next().is_some() {
        title.push('…');
    }
    title
}

#[cfg(test)]
#[test]
fn rename_accepts_the_first_keystroke_without_a_second_click() -> anyhow::Result<()> {
    use rune::{Env, Key, KeyEvent, Runtime};
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(crate::Score::load(&source, true)?);
    s.switch(crate::Page::Tracks);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    rt.click("tracks-rename");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("tracks-name"));
    rt.key(KeyEvent::from(Key::Text("Harbor".into())));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.doc().tracks()[rt.state.track].name(),
        "Harbor"
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn forge_naming_apply_unchanged_title_keeps_track_and_displays_new_instrument() -> anyhow::Result<()>
{
    use rune::{Env, Runtime};
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Song.rizz"))?;
    let mut score = crate::Score::load(&path, true)?;
    let id = score.ctl.add_forge_track("Gold Finch")?;
    score.reindex();
    let mut s = Studio::new(score);
    s.select_track(1);
    s.switch(crate::Page::Tracks);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    rt.click("tracks-rename");
    rt.frame(0.016);
    rt.click("tracks-apply");
    rt.frame(0.016);
    rt.update(|s, _| s.run(|c| c.assign_live_preset(id, "Ballast")));
    rt.frame(0.016);
    assert_eq!(rt.state.song.doc().track(id).unwrap().name(), "Gold Finch");
    let elements = rt.elements();
    let label = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("tracks-instrument"))
        .and_then(|e| e.label.as_deref());
    assert_eq!(label, Some("Instrument: Forge · Ballast"));
    Ok(())
}

fn tint(rgb: Rgb) -> Color {
    Color::srgb_u8(rgb.r, rgb.g, rgb.b)
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let tracks = s.song.doc().tracks();
    let count = tracks.len();
    let rows = ((h / u - 108.) / 38.).floor().max(1.) as usize;
    let start = s.track / rows * rows;
    let mut panel = el().size(w, h).fill(p.panel).child(
        p.label(format!("Tracks    /    {count}"), 21., 700., p.accent)
            .absolute(22. * u, 16. * u),
    );
    panel = panel.child(
        p.control("track-forge", "+ Forge instrument", 176., false, |s| {
            s.apply_action("track-forge")
        })
        .absolute(270. * u, 16. * u),
    );
    for (i, (title, role)) in [
        ("+ Audio", Role::Track),
        ("+ Group", Role::Group),
        ("+ Echo", Role::Echo),
        ("+ Room", Role::Room),
    ]
    .into_iter()
    .enumerate()
    {
        let add = guarded(s, move |c| {
            if role == Role::Track {
                c.add_track(&format!("Audio {}", count + 1))?;
            } else {
                c.add_mix_bus(role)?;
            }
            Ok(())
        });
        panel = panel.child(
            p.control(&format!("tracks-add-{i}"), title, 96., false, move |s| {
                if !can_create(s) {
                    return;
                }
                add(s);
                if s.notice.is_empty()
                    && let Some(id) = s.song.doc().tracks().get(count).map(|t| t.id())
                {
                    crate::forge::track_added(s);
                    choose(s, id);
                }
            })
            .absolute((460. + 106. * i as f32) * u, 16. * u),
        );
    }
    #[cfg(feature = "manifold-experimental")]
    {
        panel = panel.child(
            p.control("track-manifold", "+ Plucked String", 150., false, |s| {
                create(s, Create::Strings)
            })
            .absolute(238. * u, h - 42. * u),
        );
        if tracks
            .get(s.track)
            .is_some_and(|t| crate::typing::native_candidate(t))
        {
            panel = panel.child(
                p.control("track-manifold-open", "Edit part", 92., false, |s| {
                    s.switch(crate::Page::Notes)
                })
                .absolute(394. * u, h - 42. * u),
            );
        }
    }
    for (i, t) in tracks.iter().enumerate().skip(start).take(rows) {
        let id = t.id();
        let y = (66. + 38. * (i - start) as f32) * u;
        let state = match s.song.ctl.track_locked(id) {
            Ok(true) => "Locked".into(),
            Err(_) => "Protected".into(),
            Ok(false) if rizz_engine::freeze::is_frozen(t) => "Frozen".into(),
            Ok(false) => format!("{} clips", t.clips().len()),
        };
        panel = panel
            .child(
                el().size(7. * u, 28. * u)
                    .radius(3. * u)
                    .fill(crate::art::lane_colour(t, i))
                    .absolute(22. * u, y),
            )
            .child(
                p.control(
                    &format!("tracks-row-{i}"),
                    &format!("{:02}   {}", i + 1, short(t.name())),
                    280.,
                    i == s.track,
                    move |s| choose(s, id),
                )
                .label(t.name().to_owned())
                .absolute(38. * u, y),
            )
            .child(
                p.label(state, 13., 550., p.dim)
                    .absolute(332. * u, y + 5. * u),
            );
    }
    for (i, (title, index)) in [
        ("Previous", start.checked_sub(rows)),
        ("Next", Some(start + rows)),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(t) = index.and_then(|i| tracks.get(i)) {
            let id = t.id();
            panel = panel.child(
                p.control(&format!("tracks-page-{i}"), title, 92., false, move |s| {
                    choose(s, id)
                })
                .absolute((22. + 102. * i as f32) * u, h - 42. * u),
            );
        }
    }
    let Some(t) = tracks.get(s.track) else {
        return panel.child(
            p.label("Add an audio track to begin.", 16., 600., p.dim)
                .absolute(460. * u, 78. * u),
        );
    };
    let id = t.id();
    let (mute, solo) = (t.mute(), t.solo());
    panel = panel
        .child(
            p.label(
                format!("Track {:02}    {}", s.track + 1, t.name()),
                20.,
                700.,
                p.accent,
            )
            .max_w(438. * u)
            .truncate()
            .help_when_truncated(t.name().to_owned())
            .absolute(460. * u, 72. * u),
        )
        .child(
            p.label(
                format!(
                    "{} clips    /    {} devices",
                    t.clips().len(),
                    t.devices().len()
                ),
                14.,
                550.,
                p.dim,
            )
            .absolute(460. * u, 110. * u),
        )
        .child(
            p.control(
                "tracks-mute",
                "Mute",
                72.,
                mute,
                guarded(s, move |c| c.set_mute(id, !mute)),
            )
            .absolute(912. * u, 72. * u),
        )
        .child(
            p.control(
                "tracks-solo",
                "Solo",
                72.,
                solo,
                guarded(s, move |c| c.set_solo(id, !solo)),
            )
            .absolute(994. * u, 72. * u),
        );
    if let Some(instrument) = rizzdaw_rune::controller::forge::instrument_name(t) {
        let title = format!("Instrument: Forge · {instrument}");
        panel = panel.child(
            p.label(&title, 14., 600., p.ink)
                .key("tracks-instrument")
                .label(title.clone())
                .max_w((w - 680. * u).max(1.))
                .truncate()
                .help_when_truncated(title)
                .absolute(660. * u, 110. * u),
        );
    }
    let locked = match s.song.ctl.track_locked(id) {
        Ok(value) => value,
        Err(e) => {
            return panel.child(
                p.label(e.to_string(), 14., 550., p.dim)
                    .absolute(460. * u, 160. * u),
            );
        }
    };
    let frozen = rizz_engine::freeze::is_frozen(t);
    if locked || !frozen {
        panel = panel.child(
            p.control(
                "tracks-lock",
                if locked { "Unlock track" } else { "Lock track" },
                128.,
                locked,
                guarded(s, move |c| c.set_track_locked(id, !locked)),
            )
            .absolute(938. * u, 150. * u),
        );
    }
    if locked || frozen {
        let hint = if locked {
            "Arrangement locked. Mix controls remain live."
        } else {
            "Thaw this track before editing."
        };
        return panel.child(p.label(hint, 15., 550., p.dim).absolute(460. * u, 155. * u));
    }
    if s.tracks.target == Some(id) && s.tracks.snapshot.ptr_eq(&Arc::downgrade(s.song.doc())) {
        panel = panel
            .child(
                text_input(&s.tracks.name, TextStyle::new(14. * u, 550.))
                    .key("tracks-name")
                    .label("Track name")
                    .single_line()
                    .on_mount(|_: &mut Studio, tx| tx.focus("tracks-name", false))
                    .max_len(256)
                    .size(275. * u, 34. * u)
                    .padding(6. * u)
                    .fill(p.bg)
                    .color(p.accent)
                    .caret_color(p.accent)
                    .border(1., p.accent)
                    .on_edit(|s: &mut Studio| &mut s.tracks.name)
                    .on_submit(|s: &mut Studio, _| rename(s))
                    .absolute(460. * u, 147. * u),
            )
            .child(
                p.control("tracks-apply", "Apply", 80., true, rename)
                    .absolute(744. * u, 150. * u),
            )
            .child(
                p.control("tracks-cancel", "Cancel", 80., false, |s| {
                    s.tracks = State::default()
                })
                .absolute(834. * u, 150. * u),
            );
    } else {
        panel = panel.child(
            p.control("tracks-rename", "Rename…", 130., false, move |s| {
                begin_rename(s, id);
            })
            .absolute(460. * u, 150. * u),
        );
    }
    panel = panel.child(
        p.label(
            if t.color() == crate::art::AUTO_COLOUR {
                "TRACK COLOR    /    Auto by track number".into()
            } else {
                format!("TRACK COLOR    /    {}", t.color())
            },
            13.,
            700.,
            p.dim,
        )
        .absolute(460. * u, 211. * u),
    );
    let colors = [
        crate::art::AUTO_COLOUR,
        Rgb::new(82, 201, 184),
        Rgb::new(112, 202, 114),
        Rgb::new(217, 213, 92),
        Rgb::new(250, 175, 75),
        Rgb::new(250, 114, 91),
        Rgb::new(228, 105, 163),
        Rgb::new(183, 151, 246),
        Rgb::new(104, 177, 238),
        Rgb::new(100, 209, 236),
        Rgb::new(169, 182, 194),
    ];
    let step = ((w / u - 472.) / colors.len() as f32).clamp(32., 56.);
    for (i, rgb) in colors.into_iter().enumerate() {
        let selected = rgb == t.color();
        let auto = rgb == crate::art::AUTO_COLOUR;
        panel = panel.child(
            p.control(
                &format!("tracks-color-{i}"),
                if auto { "Auto" } else { "" },
                step - 4.,
                selected,
                guarded(s, move |c| c.set_track_color(id, rgb)),
            )
            .label(if auto {
                "Automatic track color".to_owned()
            } else {
                format!("Track color {rgb}")
            })
            .press_on_return()
            .fill(if auto {
                if selected { p.accent } else { p.bg }
            } else {
                tint(rgb)
            })
            .border(if selected { 3. * u } else { 0. }, p.ink)
            .absolute((460. + step * i as f32) * u, 242. * u),
        );
    }
    panel = panel.child(
        p.label("MOVE TRACK", 13., 700., p.dim)
            .absolute(460. * u, 305. * u),
    );
    for (i, (title, to)) in [
        ("First", 0),
        ("Up", s.track.saturating_sub(1)),
        ("Down", (s.track + 1).min(count - 1)),
        ("Last", count - 1),
    ]
    .into_iter()
    .enumerate()
    {
        if to != s.track {
            panel = panel.child(
                p.control(
                    &format!("tracks-move-{i}"),
                    title,
                    128.,
                    false,
                    guarded(s, move |c| c.reorder_track(id, to)),
                )
                .absolute((460. + 143. * i as f32) * u, 336. * u),
            );
        }
    }
    panel
}
