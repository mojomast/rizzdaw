use super::{
    Studio,
    edit::ctxmenu,
    score::{BAR, Score},
};
use rizz_core::{Clip, Track, TrackId};
use rune::{Anim, Color, Curve, Easing, El, Shape, TextStyle, canvas, el, text};

#[path = "arrange_mix.rs"]
pub(crate) mod arrange_mix;
#[path = "art/channel.rs"]
pub(crate) mod channel;
#[path = "art/components.rs"]
mod components;
#[path = "art/envelopes.rs"]
mod envelopes;
#[path = "art/fade.rs"]
mod fade;
#[path = "art/home.rs"]
mod home;
pub(crate) use home::{AUTO_COLOUR, LaneHeight, lane_colour};
#[path = "art/theme.rs"]
pub(crate) mod theme;

fn seek_edge(s: &mut Studio, forward: bool, tx: &mut rune::Tx) {
    if s.lost
        || tx.text_focused()
        || s.edit.context.is_open()
        || s.edit.tempo_entry.is_some()
        || s.edit.rename_entry.is_some()
        || s.edit.fade_entry.is_some()
        || s.edit.drag.is_some()
        || s.edit.trim_drag.is_some()
        || s.edit.fade_drag.is_some()
        || s.edit.slip_drag.is_some()
        || s.edit.file_drop.is_some()
        || s.song.ctl.undo_stack().in_gesture()
        || s.record.active()
        || s.midiin.active()
        || s.automation.active()
    {
        return;
    }
    let Some(tick) = s.song.index.adjacent_edge(s.position, forward) else {
        return;
    };
    // Use the normal transport path, including cue invalidation. Project
    // an accepted seek for quick repeats; telemetry remains authoritative.
    s.seek(tick);
    if s.notice.is_empty() {
        s.position = tick;
        s.follow_tick(tx);
        s.cursor_position();
        tx.instant();
    }
}

/// Quick ease-out hovers: fast enough to feel immediate, smooth enough that
/// the interface reads as alive rather than binary. Enter is snappier than exit.
pub(super) fn hover_enter() -> Anim {
    Curve::tween(0.08, Easing::EASE_OUT).into()
}
pub(super) fn hover_exit() -> Anim {
    Curve::tween(0.18, Easing::EASE_OUT).into()
}

/// A clip length's exact span in source frames at the media's native rate.
/// The conversion is rounded once over the whole length — never accumulated
/// per tick — so bar-aligned lengths stay exact at every sample rate.
fn length_frames(ticks: i64, bpm: f64, rate: u32) -> u64 {
    (ticks as f64 * rizzdaw_rune::timeline::frames_per_tick(bpm, rate)).round() as u64
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Precision,
    Instrument,
    Minimal,
}

pub struct Palette {
    pub(crate) tokens: rizzdaw_rune::design::Tokens,
    theme: Option<theme::Theme>,
    pub bg: Color,
    pub panel: Color,
    pub accent: Color,
    pub dim: Color,
    pub scale: f32,
    device_scale: f32,
    pub ink: Color,
    pub grid: Color,
    style: Style,
}

// Give Settings a full label at the compact breakpoint. Only the project
// name yields space; the header and the menu must agree on Stop's hit box.
fn transport_shift(w: f32, u: f32) -> f32 {
    if w < 1000. * u {
        0.
    } else {
        (1056. - w / u).max(0.)
    }
}

pub(super) fn stop_bounds(w: f32, u: f32) -> [f32; 4] {
    let x = if w < 1000. * u {
        252.
    } else {
        602. - transport_shift(w, u)
    };
    [x * u, 44. * u, (x + 32.) * u, 72. * u]
}

fn tint(track: &Track) -> Color {
    let rgb = track.color();
    Color::srgb_u8(rgb.r, rgb.g, rgb.b)
}

fn submit_clip_name(s: &mut Studio, tx: &mut rune::Tx) {
    let Some(mut entry) = s.edit.rename_entry.take() else {
        return;
    };
    let selected = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .and_then(|t| t.clips().get(s.clip));
    if s.lost
        || s.page != super::Page::Arrange
        || s.automation.active()
        || !std::sync::Arc::ptr_eq(&entry.snapshot, s.song.doc())
        || entry.revision != s.song.ctl.document_revision()
        || selected.is_none_or(|c| c.id() != entry.clip)
    {
        s.notice = "Selection or project changed · edit the clip name again".into();
        return;
    }
    s.run(|c| c.rename_clip(entry.clip, &entry.edit.text));
    if s.notice.is_empty() {
        tx.focus("arrangement", true);
    } else {
        entry.rejected = Some(entry.edit.text.clone());
        s.edit.rename_entry = Some(entry);
    }
}

pub(crate) fn short(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_owned();
    }
    format!(
        "{}…",
        name.chars().take(max.saturating_sub(1)).collect::<String>()
    )
}

// WI-SPLITFADE-92: show the two retained fades in playback frames. A
// document restored by Undo must not resurrect an earlier menu command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SplitRead {
    clip: rizz_core::ClipId,
    revision: u64,
    at: i64,
    rate: u32,
    left_in: i64,
    right_out: i64,
    right_offset: i64,
    windows: Option<[rizzdaw_rune::controller::AudioWindow; 2]>,
    aligned: [Option<AlignedCut>; 2],
    common: Option<AlignedCut>,
    opposite: Option<AlignedCut>,
    common_here: bool,
    conflict: Option<rizzdaw_rune::controller::SplitConflict>,
    release_loss: Option<(u32, i64)>,
    shortens: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AlignedCut {
    tick: i64,
    fade_in: i64,
    fade_out: i64,
    shortens: bool,
}

impl SplitRead {
    // Menu actions share this immutable snapshot; a fresh capture still
    // compares by value before a split can reach the controller.
    fn capture(s: &Studio) -> Option<std::sync::Arc<Self>> {
        use crate::edit::FadeEdge;
        let source = s.selected()?;
        let clip = source.id();
        if s.edit.group.len() > 1 && s.edit.group.contains(&clip) {
            return None;
        }
        let ctl = &s.song.ctl;
        let (l, r) = ctl.preview_split(clip, s.position).ok()?;
        let windows = if crate::Controller::midi_grid(&l).is_ok() || ctl.drum_rack(clip).is_ok() {
            None
        } else {
            ctl.audio_window(&l)
                .zip(ctl.audio_window(&r))
                .map(|(left, right)| [left, right])
        };
        let rate = ctl.render_rate();
        let map = rizz_core::ConstantTempoMap::new(s.song.doc().tempo(), rate).ok()?;
        let span = |c: &rizz_core::Clip, edge, length| {
            fade::frames(
                &map,
                edge,
                c.start(),
                c.end(),
                length,
                ctl.audio_clip_frames(c),
            )
        };
        let left_in = span(&l, FadeEdge::In, l.fade_in().get());
        let right_out = span(&r, FadeEdge::Out, r.fade_out().get());
        let original_in = span(source, FadeEdge::In, source.fade_in().get());
        let original_out = span(source, FadeEdge::Out, source.fade_out().get());
        let shortens = l.fade_in() != source.fade_in()
            || r.fade_out() != source.fade_out()
            || left_in < original_in
            || right_out < original_out;
        let check = |tick| {
            if tick == s.position {
                return Some(AlignedCut {
                    tick,
                    fade_in: left_in,
                    fade_out: right_out,
                    shortens,
                });
            }
            let (a, b) = ctl.preview_split(clip, tick).ok()?;
            let first = ctl.audio_window(&a)?;
            let second = ctl.audio_window(&b)?;
            if first.splice_delta(second) != Some(0) {
                return None;
            }
            let fade_in = span(&a, FadeEdge::In, a.fade_in().get());
            let fade_out = span(&b, FadeEdge::Out, b.fade_out().get());
            Some(AlignedCut {
                tick,
                fade_in,
                fade_out,
                shortens: a.fade_in() != source.fade_in()
                    || b.fade_out() != source.fade_out()
                    || fade_in < original_in
                    || fade_out < original_out,
            })
        };
        let (aligned, common, opposite, common_here, conflict, release_loss, shortens) =
            match windows {
                Some([left, right]) => {
                    let options = ctl.split_options(source, s.position);
                    let [before, after, shared, intact] = options.candidates;
                    let mut aligned = if left.splice_delta(right).is_some_and(|d| d != 0) {
                        [before, after].map(|at| at.and_then(check))
                    } else {
                        [None; 2]
                    };
                    let mut common = intact.or(shared).and_then(|tick| {
                        aligned
                            .iter()
                            .flatten()
                            .find(|c| c.tick == tick)
                            .copied()
                            .or_else(|| check(tick))
                    });
                    // A cut that only truncates at another render rate is still
                    // unsafe to recommend as preserving both fades.
                    if let Some(cut) = &mut common {
                        cut.shortens |= intact.is_none();
                        for side in aligned.iter_mut().flatten().filter(|c| c.tick == cut.tick) {
                            *side = *cut;
                        }
                    }
                    let here = shared == Some(s.position);
                    // If the playhead itself is safe there is nothing to fix.
                    // Otherwise the nearest safe tick won the earlier tie; also
                    // offer the other direction when both sides are available.
                    let opposite = intact.filter(|&tick| tick != s.position).and_then(|tick| {
                        let side = usize::from(tick < s.position);
                        options.safe_sides[side].and_then(check)
                    });
                    (
                        aligned,
                        common,
                        opposite,
                        here,
                        options.conflict,
                        options.release_loss,
                        shortens || (here && intact != shared),
                    )
                }
                None => ([None; 2], None, None, false, None, None, shortens),
            };
        Some(std::sync::Arc::new(Self {
            clip,
            revision: ctl.document_revision(),
            at: s.position,
            rate,
            left_in,
            right_out,
            right_offset: r.source_offset().get(),
            windows,
            aligned,
            common,
            opposite,
            common_here,
            conflict,
            release_loss,
            shortens,
        }))
    }

    fn choices(&self) -> [(&'static str, Option<AlignedCut>); 4] {
        let extra = |cut: &AlignedCut| cut.tick != self.at && !self.aligned.contains(&Some(*cut));
        [
            ("ctx-clip-split-before", self.aligned[0]),
            ("ctx-clip-split-after", self.aligned[1]),
            ("ctx-clip-split-common", self.common.filter(extra)),
            ("ctx-clip-split-opposite", self.opposite.filter(extra)),
        ]
    }

    fn label(&self) -> String {
        let Some([left, right]) = self.windows else {
            return "Split at playhead".into();
        };
        let describe = |delta: Option<i64>| match delta {
            Some(0) => "aligned".to_owned(),
            Some(n) if n > 0 => format!("skip {n}f"),
            Some(n) => format!("repeat {}f", n.unsigned_abs()),
            None => "silence at cut".to_owned(),
        };
        let seam = describe(left.splice_delta(right));
        let conflict = match self.conflict {
            Some(c) if c.rate != self.rate => format!("\n{} Hz · {}", c.rate, describe(c.delta)),
            _ => String::new(),
        };
        let rates = match self.common {
            _ if self.common_here => "\n44.1 / 48 / 96 kHz aligned",
            None if left.splice_delta(right).is_some() => "\nNo common cut within one beat",
            _ => "",
        };
        let loss = match self.release_loss {
            Some((hz, frames)) => format!("\n{hz} Hz · fade-out loses {frames}f"),
            None => String::new(),
        };
        let warning = if self.shortens {
            if self.common.is_some_and(|cut| !cut.shortens) {
                "\nShortens a fade"
            } else {
                "\nShortens fade · no shared fix"
            }
        } else {
            ""
        };
        format!(
            "Split · {seam} · {} Hz{conflict}\nLeft {}f + {} silent · in {}f\nRight {}f + {} silent · out {}f{rates}{warning}{loss}",
            self.rate,
            left.played,
            left.silent,
            self.left_in,
            right.played,
            right.silent,
            self.right_out
        )
    }

    fn current(&self, s: &Studio) -> bool {
        self.revision == s.song.ctl.document_revision()
            && self.rate == s.song.ctl.render_rate()
            && self.at == s.position
            && s.selected().is_some_and(|c| c.id() == self.clip)
            && !(s.edit.group.len() > 1 && s.edit.group.contains(&self.clip))
    }
}

fn arrangement_entries(s: &Studio) -> Vec<ctxmenu::Entry> {
    use ctxmenu::Entry as Menu;
    match s.edit.context.open_target() {
        Some(ctxmenu::Target::Clip(preview)) => {
            let Some(clip) = s.selected() else {
                return Vec::new();
            };
            let Some(track) = s.song.doc().tracks().get(s.track) else {
                return Vec::new();
            };
            let locked = s.song.ctl.track_locked(track.id()).unwrap_or(true);
            let editable = !locked && !rizz_engine::freeze::is_frozen(track);
            let multi = s.edit.group.len() > 1 && s.edit.group.contains(&clip.id());
            let position = s.position;
            let split = match preview {
                Some(p) if editable && !multi && p.current(s) => {
                    Menu::item("ctx-clip-split", p.label(), "", true)
                }
                _ => {
                    let label = if position <= clip.start().get() || position >= clip.end().get() {
                        "Split · playhead outside clip"
                    } else if preview.is_some() {
                        "Split · reopen menu"
                    } else {
                        "Split unavailable"
                    };
                    Menu::item("ctx-clip-split", label, "", false)
                }
            };
            let step = s.drag_step_name();
            // The overlap the clip participates in, as either member. Its
            // length is derived geometry — the only length a crossfade can
            // ever have — and the pair state reads off the incoming clip.
            let overlap = rizzdaw_rune::controller::overlaps(track.clips())
                .into_iter()
                .find(|ov| {
                    let clips = track.clips();
                    clips[ov.left].id() == clip.id() || clips[ov.left + 1].id() == clip.id()
                });
            let mut entries = vec![
                Menu::item("ctx-clip-cut", "Cut", "Ctrl+X", editable),
                Menu::item("ctx-clip-copy", "Copy", "Ctrl+C", editable),
                Menu::item("ctx-clip-duplicate", "Duplicate", "Ctrl+D", editable),
                Menu::item("ctx-clip-delete", "Delete", "Delete", editable),
                Menu::separator(),
                split,
            ];
            entries.splice(4..4, crate::sampler::arrangement::entries(s));
            if let Some(p) = preview {
                for (key, cut) in p.choices() {
                    if let Some(cut) = cut {
                        let shared = Some(cut) == p.common || Some(cut) == p.opposite;
                        let rates = if shared {
                            "\n44.1 / 48 / 96 kHz aligned"
                        } else {
                            ""
                        };
                        let label = format!(
                            "Aligned split · {:+} ticks\nIn {}f · out {}f{rates}{}",
                            cut.tick - p.at,
                            cut.fade_in,
                            cut.fade_out,
                            if cut.shortens {
                                "\nShortens a fade"
                            } else if p.shortens && shared {
                                "\nKeeps both fades"
                            } else {
                                ""
                            }
                        );
                        entries.push(Menu::item(
                            key,
                            label,
                            "",
                            editable && !multi && p.current(s),
                        ));
                    }
                }
            }
            entries.extend([
                Menu::item(
                    "ctx-clip-consolidate",
                    "Consolidate clips",
                    "Ctrl+J",
                    editable && multi,
                ),
                Menu::item("ctx-clip-loop", "Loop clip", "", editable),
            ]);
            if let Some(ov) = overlap {
                let length = ov.end - ov.start;
                entries.push(Menu::item(
                    "ctx-clip-crossfade",
                    format!(
                        "{}  ·  {length} ticks",
                        if ov.paired {
                            "Remove crossfade"
                        } else {
                            "Crossfade overlap"
                        }
                    ),
                    "",
                    editable,
                ));
            }
            entries.extend([
                Menu::separator(),
                Menu::item(
                    "ctx-clip-start-earlier",
                    format!("Trim start earlier  ·  {step}"),
                    "",
                    editable,
                ),
                Menu::item(
                    "ctx-clip-start-later",
                    format!("Trim start later  ·  {step}"),
                    "",
                    editable,
                ),
                Menu::item(
                    "ctx-clip-end-earlier",
                    format!("Trim end earlier  ·  {step}"),
                    "",
                    editable,
                ),
                Menu::item(
                    "ctx-clip-end-later",
                    format!("Trim end later  ·  {step}"),
                    "",
                    editable,
                ),
            ]);
            if crate::Controller::midi_overview(clip).is_some() {
                entries.push(Menu::item(
                    "ctx-clip-compare-takes",
                    "Compare alternate MIDI takes…",
                    "",
                    editable && !multi && crate::Controller::midi_grid(clip).is_ok(),
                ));
            }
            entries
        }
        Some(ctxmenu::Target::Track) => {
            let Some(track) = s.song.doc().tracks().get(s.track) else {
                return Vec::new();
            };
            let locked = s.song.ctl.track_locked(track.id()).unwrap_or(false);
            let frozen = rizz_engine::freeze::is_frozen(track);
            let freezable = frozen
                || track
                    .clips()
                    .iter()
                    .any(|clip| rizz_engine::freeze::has_pattern(clip));
            let printable = !locked && !frozen && !track.clips().is_empty();
            vec![
                Menu::check("ctx-track-mute", "Mute", "", track.mute()),
                Menu::check("ctx-track-solo", "Solo", "", track.solo()),
                Menu::separator(),
                Menu::item(
                    "ctx-track-freeze",
                    if frozen { "Thaw track" } else { "Freeze track" },
                    "",
                    !locked && freezable,
                ),
                Menu::item("ctx-track-bounce", "Bounce track in place", "", printable),
                Menu::item("ctx-track-print", "Print track to new lane", "", printable),
                Menu::separator(),
                Menu::check("ctx-track-lock", "Lock track", "", locked),
                Menu::item(
                    "ctx-track-properties",
                    "Rename / track properties…",
                    "",
                    true,
                ),
            ]
        }
        Some(ctxmenu::Target::Empty { lane, .. }) => {
            let lane_valid = lane.is_some_and(|lane| lane < s.song.doc().tracks().len());
            vec![
                Menu::item(
                    "ctx-empty-paste",
                    "Paste at clicked position",
                    "",
                    lane_valid && !s.clipboard_is_empty(),
                ),
                Menu::separator(),
                Menu::item("ctx-empty-insert-track", "Insert track", "", true),
            ]
        }
        _ => Vec::new(),
    }
}

/// Run the existing whole-track print/replace render operations with the same
/// post-render selection and feedback the Bounce page applies.
fn print_or_bounce_track(s: &mut Studio, track: TrackId, print: bool) {
    let mut result = None;
    s.run(|ctl| {
        result = Some(if print {
            ctl.print_track(track)?
        } else {
            ctl.bounce_in_place(track)?
        });
        Ok(())
    });
    if let Some(id) = result
        && let Some((lane, index)) =
            s.song
                .doc()
                .tracks()
                .iter()
                .enumerate()
                .find_map(|(lane, track)| {
                    track
                        .clips()
                        .iter()
                        .position(|clip| clip.id() == id)
                        .map(|index| (lane, index))
                })
    {
        s.select_clip(lane, index);
        s.first = s
            .first
            .min(lane)
            .max((lane + 1).saturating_sub(s.visible_rows.get()));
        s.notice = if print {
            "Print created · unmute the new lane to audition it"
        } else {
            "Bounced in place · Undo restores the source"
        }
        .into();
    }
}

fn arrangement_execute(s: &mut Studio, _tx: &mut rune::Tx, key: &str, target: &ctxmenu::Target) {
    match key {
        "ctx-clip-cut" => s.apply_action("cut"),
        "ctx-clip-copy" => s.apply_action("copy"),
        "ctx-clip-duplicate" => s.apply_action("duplicate"),
        "ctx-clip-delete" => s.apply_action("delete"),
        "ctx-clip-split"
        | "ctx-clip-split-before"
        | "ctx-clip-split-after"
        | "ctx-clip-split-opposite"
        | "ctx-clip-split-common" => match target {
            ctxmenu::Target::Clip(Some(p))
                if p.current(s) && SplitRead::capture(s).as_ref() == Some(p) =>
            {
                if key == "ctx-clip-split" {
                    return s.apply_action("split");
                }
                let cut = p
                    .choices()
                    .into_iter()
                    .find(|(name, _)| *name == key)
                    .and_then(|(_, cut)| cut);
                if let Some(cut) = cut {
                    s.split_at(cut.tick)
                } else {
                    s.notice = "No aligned split within one beat".into();
                }
            }
            _ => s.notice = "Split preview changed · reopen the menu".into(),
        },
        "ctx-clip-consolidate" => super::bounce::consolidate(s),
        "ctx-clip-loop" => s.apply_action("loop-clip"),
        ctxmenu::OPEN_SAMPLE => crate::sampler::arrangement::open_selected(s, _tx),
        ctxmenu::SLICE_PADS => crate::sampler::arrangement::slice_to_pads(s, _tx),
        "ctx-clip-crossfade" => super::comp::crossfade(s),
        "ctx-clip-start-earlier" => s.apply_action("start-earlier"),
        "ctx-clip-start-later" => s.apply_action("start-later"),
        "ctx-clip-end-earlier" => s.apply_action("end-earlier"),
        "ctx-clip-end-later" => s.apply_action("end-later"),
        "ctx-clip-compare-takes" => super::takes::open(s),
        "ctx-track-mute" | "ctx-track-solo" | "ctx-track-freeze" | "ctx-track-bounce"
        | "ctx-track-print" | "ctx-track-lock" => {
            let Some(track) = s.song.doc().tracks().get(s.track) else {
                return;
            };
            let id = track.id();
            let (mute, solo) = (track.mute(), track.solo());
            let frozen = rizz_engine::freeze::is_frozen(track);
            let locked = s.song.ctl.track_locked(id).unwrap_or(false);
            match key {
                "ctx-track-mute" => s.run(|ctl| ctl.set_mute(id, !mute)),
                "ctx-track-solo" => s.run(|ctl| ctl.set_solo(id, !solo)),
                "ctx-track-freeze" if frozen => s.run(|ctl| ctl.thaw_track(id)),
                "ctx-track-freeze" => s.run(|ctl| ctl.freeze_track(id)),
                "ctx-track-bounce" => print_or_bounce_track(s, id, false),
                "ctx-track-print" => print_or_bounce_track(s, id, true),
                "ctx-track-lock" => s.run(|ctl| ctl.set_track_locked(id, !locked)),
                _ => {}
            }
        }
        "ctx-track-properties" => s.switch(super::Page::Tracks),
        "ctx-empty-paste" => {
            if let ctxmenu::Target::Empty {
                lane: Some(lane),
                tick,
            } = target
            {
                s.paste_clip_at(*lane, *tick);
            }
        }
        "ctx-empty-insert-track" => s.apply_action("track-add"),
        _ => {}
    }
}

/// Open the clip menu while preserving an existing multi-selection when the
/// pressed clip belongs to it, as desktop arrange pages do.
fn open_clip_menu(
    s: &mut Studio,
    tx: &mut rune::Tx,
    row: usize,
    index: usize,
    clip: rizz_core::ClipId,
    anchor: [f32; 2],
) {
    if !crate::sampler::arrangement::can_target(s, row, index, clip) {
        return;
    }
    if s.edit.group.len() > 1 && s.edit.group.contains(&clip) {
        s.track = row;
        s.clip = index;
    } else {
        s.select_clip(row, index);
    }
    let preview = SplitRead::capture(s);
    ctxmenu::open(
        s,
        ctxmenu::Surface::Arrange,
        ctxmenu::Target::Clip(preview),
        anchor,
        "arrangement",
        tx,
    );
}

impl Palette {
    pub fn new(style: Style, w: f32, h: f32, device_scale: f32) -> Self {
        let t = crate::session::direction_for_style(style).tokens();
        Self {
            tokens: t,
            theme: None,
            bg: t.background,
            panel: t.panel,
            ink: t.text,
            accent: t.accent,
            grid: t.stroke,
            dim: t.secondary,
            scale: (w / 1440.).min(h / 860.).clamp(1., 1.55),
            style,
            device_scale,
        }
    }

    pub fn label(&self, msg: impl AsRef<str>, size: f32, weight: f32, c: Color) -> El {
        text(msg.as_ref().to_owned())
            .font(TextStyle::new(size * self.scale, weight))
            .color(c)
    }

    pub(super) fn control(
        &self,
        key: &str,
        name: &str,
        width: f32,
        active: bool,
        action: impl Fn(&mut Studio) + 'static,
    ) -> El {
        self.text_button(key, name, width, active, true, action)
    }

    pub fn header(&self, s: &Studio, w: f32) -> El {
        self.preview().render_header(s, w)
    }

    fn render_header(&self, s: &Studio, w: f32) -> El {
        let u = self.scale;
        let mut logo = Shape::new();
        for (i, height) in [10., 19., 28., 13., 23., 7.].into_iter().enumerate() {
            logo = logo.rounded_rect(
                [i as f32 * 5., (28. - height) / 2., 3., height],
                1.5,
                self.accent,
            );
        }
        // Three rows in the same 124-point budget the chrome always had:
        // the menu bar, the transport/identity header, and the contextual
        // strip. File, edit and workspace actions live in the menus now.
        let mut head = el()
            .size(w, 124. * u)
            .fill(self.bg)
            .child(super::menus::bar(s, self, w).absolute(0., 0.))
            .child(
                canvas(logo.view_box(30., 28.))
                    .size(30. * u, 28. * u)
                    .absolute(16. * u, 44. * u),
            );
        // Compact tier: below 1000xscale the fixed transport cluster
        // collides with the edit transport anchored at w-158 (at the 640
        // floor the stop button and position readout overflow the panel).
        // Identity text hides, and the cluster slides
        // left into the freed space, ending ahead of w-158 at the floor.
        let narrow = w < 1000. * u;
        let shift = transport_shift(w, u);
        if !narrow {
            let source = s.song.ctl.source();
            let file = source.file_name().unwrap_or_default().to_string_lossy();
            let title = &s.song.doc().meta().title;
            let show_title = !title.is_empty()
                && source.file_stem().and_then(|n| n.to_str()) != Some(title.as_str());
            let help = format!("File: {}\nTitle: {title}", source.display());
            head = head
                .child(
                    self.label("RizzDAW", 20., 780., self.ink)
                        .absolute(55. * u, 45. * u),
                )
                .child(
                    self.label(file, 16., 600., self.ink)
                        .key("transport-project-file")
                        .size((198. - shift) * u, 21. * u)
                        .truncate_middle()
                        .help(help.clone())
                        .absolute(180. * u, if show_title { 40. * u } else { 48. * u }),
                );
            if show_title {
                head = head.child(
                    self.label(format!("Title: {title}"), 11., 500., self.dim)
                        .key("transport-project-title")
                        .size((198. - shift) * u, 15. * u)
                        .truncate()
                        .help(help)
                        .absolute(180. * u, 61. * u),
                );
            }
        }
        let tempo_x = if narrow { 54. } else { 390. - shift };
        let (home_x, pos_x) = if narrow {
            (180., 330.)
        } else {
            (530. - shift, 680. - shift)
        };
        let show_position = w >= 620. * u;
        // On compact screens the beat marks sit under tempo, leaving both
        // stereo channels directly below the position and master peak.
        let stacked = w <= 1170. * u;
        let (meter_x, meter_width) = if stacked {
            (pos_x * u, 117. * u)
        } else {
            (810. * u, (w - 1110. * u).min(208. * u))
        };
        let group_end = if !stacked {
            meter_x + meter_width + 8. * u
        } else if show_position {
            (pos_x + 125.) * u
        } else {
            (home_x + 146.) * u
        };
        // A single backing plate groups the clock, transport and live
        // readouts. Keep every button in the menu's window coordinates.
        let group_x = (tempo_x - 5.) * u;
        head = head.child(
            el().key("transport-group")
                .size(group_end - group_x, 40. * u)
                .absolute(group_x, 38. * u)
                .radius(8. * u)
                .fill(self.panel)
                .border(
                    1.,
                    if s.performance_take.recording() || s.record.capturing() {
                        self.record_ink()
                    } else if s.playing {
                        self.accent
                    } else {
                        self.grid
                    },
                )
                .a11y_hidden(),
        );
        let tempo_w = (home_x - tempo_x - 8.) * u;
        head = head.child(
            el().key("tempo-readout")
                .size(tempo_w, 28. * u)
                .radius(4. * u)
                .hover_fill(self.control_hover())
                .label(format!("{:.1} BPM · 4/4", s.song.doc().tempo().get()))
                .child(
                    self.label(
                        format!("{:.1} BPM", s.song.doc().tempo().get()),
                        14.,
                        700.,
                        self.accent,
                    )
                    .absolute(4. * u, 5. * u),
                )
                .child(
                    el().size(1., 16. * u)
                        .fill(self.grid)
                        .absolute(tempo_w - 33. * u, 6. * u),
                )
                .child(
                    self.label("4/4", 13., 650., self.ink)
                        .absolute(tempo_w - 26. * u, 6. * u),
                )
                // The entry replaces the +/- buttons, not this label. A
                // second down here must not blur (and discard) the draft.
                .preserve_focus_on_press(s.edit.tempo_entry.is_some())
                .on_press(|s: &mut Studio, tx: &mut rune::Tx| {
                    if let Some(entry) = &mut s.edit.tempo_entry {
                        if entry.preedit().is_none() {
                            entry.set_selection(0, entry.text.len());
                        }
                    } else {
                        super::edit::begin_tempo(s, tx);
                    }
                    // An already mounted input won't run on_mount again.
                    tx.focus("tempo-entry", false);
                })
                .help("Click to enter a tempo in beats per minute")
                .absolute(tempo_x * u, if stacked { 40. } else { 44. } * u),
        );
        let [stop_x, stop_y, _, _] = stop_bounds(w, u);
        #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
        let preserve_grain_focus = s.preserve_grain_focus();
        #[cfg(not(all(feature = "workspace-experimental", feature = "manifold-experimental")))]
        let preserve_grain_focus = false;
        head = head
            .child(
                self.transport_button("transport-home", "Return to start", "home", false, |s| {
                    if s.performance_take.active()
                        || s.record.active()
                        || s.midiin.active()
                        || s.automation.active()
                    {
                        s.notice = "Finish the take before moving to the start".into();
                        return;
                    }
                    s.seek(0);
                    if s.notice.is_empty() {
                        s.left = 0.;
                    }
                })
                .help("Return to bar 1 · Home")
                .absolute(home_x * u, 44. * u),
            )
            .child(
                self.transport_button_enabled(
                    "play",
                    if s.playing { "Pause" } else { "Play" },
                    "play",
                    s.playing,
                    !s.performance_take.active() || s.playing,
                    Studio::toggle,
                )
                .preserve_focus_on_press(preserve_grain_focus)
                .help("Play / Pause · Space")
                .absolute((home_x + 36.) * u, 44. * u),
            )
            .child(
                self.transport_button("stop", "Stop", "stop", false, |_| {})
                    .on_press(|s: &mut Studio, tx: &mut rune::Tx| {
                        s.stop_from_ui(tx, std::time::Instant::now())
                    })
                    .preserve_focus_on_press(s.performance_take.recording() || preserve_grain_focus)
                    .press_on_down()
                    .absolute(stop_x, stop_y),
            )
            .child(self.record_button(s).absolute((home_x + 108.) * u, 44. * u));
        if show_position {
            s.beat_spacing.set(30. * u);
            s.sync_beat_marker();
            let mut beats = el()
                .key("transport-beats")
                .size(120. * u, 4. * u)
                .absolute(if stacked { tempo_x } else { pos_x } * u, 69. * u)
                .a11y_hidden();
            for i in 0..4 {
                beats = beats.child(
                    el().size(27. * u, 4. * u)
                        .radius(2. * u)
                        .fill(self.grid)
                        .absolute(30. * i as f32 * u, 0.),
                );
            }
            let marker = el().size(27. * u, 4. * u).radius(2. * u);
            let (marker, position) = if let Some(take) =
                s.performance_take.progress().filter(|p| p.recording)
            {
                let (bar, beat) = take.take_bar_beat();
                (
                        marker
                            .key("transport-take-beat")
                            .absolute((beat - 1) as f32 * 30. * u, 0.)
                            .fill(self.record_ink()),
                        self.label(
                            format!("Take {bar:02}.{beat} · REC"),
                            12.,
                            700.,
                            self.record_ink(),
                        )
                        .help(format!(
                            "Take bar {bar}, beat {beat}. Timed by the app, independent of playback. Starts at {}",
                            crate::record::location(take.start)
                        )),
                    )
            } else if s.performance_take.active() {
                let beat = s.position.max(0) / rizz_core::PPQ;
                (
                    marker
                        .absolute(0., 0.)
                        .fill(self.accent)
                        .live_offset(&s.beat_marker),
                    self.label(
                        format!("Project {:03}.{}", beat / 4 + 1, beat % 4 + 1),
                        13.,
                        700.,
                        self.ink,
                    )
                    .help("Project playhead · the review strip shows the recorded take"),
                )
            } else {
                (
                    marker
                        .absolute(0., 0.)
                        .fill(self.accent)
                        .live_offset(&s.beat_marker),
                    self.label("001.1    /    – dB", 13., 700., self.ink)
                        .live_text(&s.readout)
                        .help("Bar and beat / stereo master peak. The four marks follow the beat."),
                )
            };
            head = head.child(beats.child(marker)).child(
                position
                    .key("transport-position")
                    .size(125. * u, 18. * u)
                    .absolute(pos_x * u, if stacked { 40. } else { 45. } * u),
            );
        }
        if w >= 1000. * u || (narrow && w >= 770. * u) {
            let tight = !narrow && w < 1100. * u;
            let button_w = if tight { 78. } else { 112. };
            let label = if tight { "Settings" } else { "Audio settings" };
            let offline = s.lost || s.null;
            let face = match (offline, tight) {
                (true, true) => "Audio…",
                (true, false) => "Set up audio",
                _ => label,
            };
            let mut output = self
                .control(
                    "transport-output",
                    if offline { "" } else { face },
                    button_w,
                    false,
                    |s| s.switch(crate::Page::Settings),
                )
                .label(label)
                .press_on_return()
                .absolute(w - (166. + button_w) * u, 44. * u);
            if offline {
                let ink = if s.lost {
                    self.tokens.danger
                } else {
                    self.tokens.warning
                };
                output = output
                    .px(0.)
                    .border(1., ink)
                    .child(
                        rune::row()
                            .size(button_w * u, 28. * u)
                            .absolute(0., 0.)
                            .center()
                            .gap(5. * u)
                            .child(self.offline_speaker(ink))
                            .child(
                                self.label(face, 13., 600., self.ink)
                                    .key("transport-setup-label"),
                            ),
                    )
                    .help(if s.lost {
                        "Output lost · open Settings → Retry output"
                    } else {
                        "Output off · open Settings → Retry output"
                    });
            } else {
                output = output.help("Audio settings · choose the output device");
            }
            head = head.child(output);
        }
        s.meter_width
            .set(if show_position { meter_width } else { 0. });
        if show_position {
            let scale = meter_width >= 150. * u;
            if scale {
                for (label, db, inset) in [
                    ("−60", 60., 0.),
                    ("−36", 36., 9.),
                    ("−12", 12., 9.),
                    ("0", 0., 6.),
                ] {
                    head = head.child(
                        self.label(label, 10., 600., self.dim)
                            .absolute(meter_x - inset * u + meter_width * (1. - db / 60.), 61. * u)
                            .a11y_hidden(),
                    );
                }
            }
            let top = if stacked {
                60.
            } else if scale {
                45.
            } else {
                50.
            };
            for (side, level) in s.master.iter().enumerate() {
                let y = (top + 8. * side as f32) * u;
                let mut meter = el()
                    .key(["transport-meter-l", "transport-meter-r"][side])
                    .size(meter_width, 5. * u)
                    .absolute(meter_x, y)
                    .fill(self.grid)
                    .clip_soft(1.);
                if s.playing || crate::forge::monitor_live(s) {
                    meter = meter.child(
                        el().size(meter_width, 5. * u)
                            .absolute(0., 0.)
                            .fill(if self.theme.is_some() {
                                self.tokens.ok
                            } else {
                                self.accent
                            })
                            .live_offset(level),
                    );
                }
                head = head.child(meter);
                for db in [12., 6., 3.] {
                    head = head.child(
                        el().size(1., 5. * u)
                            .absolute(meter_x + meter_width * (1. - db / 60.), y)
                            .fill(self.bg),
                    );
                }
            }
        }
        head = head.child(super::edit::transport(s, self).absolute(w - 158. * u, 44. * u));
        let mut strip = el()
            .size(w, 36. * u)
            .absolute(0., 88. * u)
            .fill(self.panel)
            .child(
                self.label(super::menus::page_name(s.page), 13., 700., self.accent)
                    .key("view-title")
                    .absolute(16. * u, 10. * u),
            );
        let timeline = matches!(s.page, super::Page::Arrange | super::Page::Edit);
        if timeline {
            let arrange = s.page == super::Page::Arrange;
            let overview = s.zoom > 1 && !s.settings.hide_overview;
            let height_button = arrange && w >= 900. * u;
            // Yield the bar count before covering either interactive target.
            let tight = height_button && overview && w < 980. * u;
            let height_x = if tight { 324. } else { 444. } * u;
            if arrange && w >= 640. * u {
                strip = strip.child(
                    self.control(
                        "record-here",
                        "Audio take",
                        88.,
                        s.record.active(),
                        crate::record::open_here,
                    )
                    // The Record page already has a navigation stop and Alt+4.
                    // Keep this timeline shortcut out of the editor's Tab path.
                    .focusable(false)
                    .help("Open Record at the selected track and cursor (Alt+4)")
                    .absolute(228. * u, 4. * u),
                );
            }
            let mut nav = vec![
                (
                    "tracks-up",
                    true,
                    self.control("tracks-up", "Up", 46., false, |s| s.scroll(-1))
                        .press_on_return()
                        .label("Scroll tracks up")
                        .help("Scroll up one track")
                        .absolute(116. * u, 4. * u),
                ),
                (
                    "tracks-down",
                    true,
                    self.control("tracks-down", "Down", 56., false, |s| s.scroll(1))
                        .press_on_return()
                        .label("Scroll tracks down")
                        .help("Scroll down one track")
                        .absolute(168. * u, 4. * u),
                ),
            ];
            if height_button {
                nav.push((
                    "lane-height",
                    true,
                    s.lane_height.button(self).absolute(height_x, 4. * u),
                ));
            }
            if !tight && w >= (if arrange { 780. } else { 700. }) * u {
                strip = strip.child(
                    self.label(
                        format!(
                            "{} {}   /   {}×",
                            (s.song.end / BAR) as u32,
                            if (s.song.end / BAR) as u32 == 1 {
                                "bar"
                            } else {
                                "bars"
                            },
                            s.zoom
                        ),
                        12.,
                        550.,
                        self.dim,
                    )
                    .w(if arrange && !height_button { 86. } else { 108. } * u)
                    .truncate()
                    .absolute(if arrange { 330. } else { 252. } * u, 10. * u),
                );
            }
            nav.extend([
                (
                    "zoom-out",
                    s.zoom != 1,
                    self.text_button("zoom-out", "Zoom out", 87., false, s.zoom != 1, |s| {
                        s.zoom_at(false, None)
                    })
                    .press_on_return()
                    .absolute(w - 320. * u, 4. * u),
                ),
                (
                    "zoom-in",
                    s.zoom != 256,
                    self.text_button("zoom-in", "Zoom in", 80., false, s.zoom != 256, |s| {
                        s.zoom_at(true, None)
                    })
                    .press_on_return()
                    .absolute(w - 228. * u, 4. * u),
                ),
                (
                    "detail",
                    true,
                    self.control(
                        "detail",
                        "Clip inspector",
                        125.,
                        s.layout.bottom_open
                            && s.layout.bottom_tab == super::layout::BottomTab::Editor
                            && s.page == super::Page::Arrange,
                        |s| {
                            super::bottom::select_keep_editor(s);
                        },
                    )
                    .press_on_return()
                    .absolute(w - 143. * u, 4. * u),
                ),
            ]);
            strip = crate::timeline_tools::DockRow::Navigation.mount(s, strip, nav);
            if overview {
                let start = if height_button {
                    height_x + 136. * u
                } else {
                    420. * u
                };
                let width = w - 328. * u - start;
                if width >= 72. * u {
                    strip = strip.child(self.navigator(s, width).absolute(start, 4. * u));
                }
            }
        } else {
            if let Some(track) = s.song.doc().tracks().get(s.track) {
                let frozen = rizz_engine::freeze::is_frozen(track);
                strip = strip
                    .child(
                        self.label(
                            format!("{:02}    {}", s.track + 1, short(track.name(), 22)),
                            13.,
                            600.,
                            self.ink,
                        )
                        .absolute(116. * u, 10. * u),
                    )
                    .child(
                        self.control(
                            "freeze-toggle",
                            if frozen { "Thaw" } else { "Freeze" },
                            81.,
                            frozen,
                            move |s| {
                                if frozen {
                                    s.thaw_track()
                                } else {
                                    s.freeze_track()
                                }
                            },
                        )
                        .absolute(w - 230. * u, 4. * u),
                    );
            }
            strip = strip.child(
                self.control("back-arrange", "Arrange   Esc", 125., false, |s| {
                    s.switch(super::Page::Arrange)
                })
                .accepts_payload(|_: &Studio, payload| {
                    payload.is::<super::browser::BrowserFileDrag>()
                })
                .on_payload_hover(|s: &mut Studio, hover, tx: &mut rune::Tx| {
                    if hover.over() && s.page == super::Page::Browser {
                        s.switch(super::Page::Arrange);
                        tx.instant();
                    }
                })
                .label("Return to arrangement; while dragging a browser file, hover here then drop on a track")
                .absolute(w - 143. * u, 4. * u),
            );
        }
        head.child(strip)
    }

    fn navigator(&self, s: &Studio, width: f32) -> El {
        let u = self.scale;
        let span = s.song.end / s.zoom as f32;
        let max = s.song.end - span;
        let step = BAR.min(span / 4.);
        let height = 28. * u;
        let thumb = (width / s.zoom as f32).max(6. * u);
        let travel = width - thumb;
        let start = travel * s.left / max;
        let mut overview = Shape::new();
        let project = |tick: i64| (tick as f32 / s.song.end.max(1.)).clamp(0., 1.) * width;
        if let Some((a, b)) = s.song.doc().loop_range() {
            let x = project(a.get());
            let span = project(b.get()) - x;
            if span > 0. {
                let enabled = s.song.doc().loop_enabled();
                overview = overview
                    .rect(
                        [x, 0., span, height],
                        self.accent.alpha(if enabled { 0.12 } else { 0.04 }),
                    )
                    .rect(
                        [x, height - 3. * u, span, 2. * u],
                        self.accent.alpha(if enabled { 1. } else { 0.35 }),
                    );
            }
        }
        let bin = width / s.song.activity.len() as f32;
        for (i, &v) in s.song.activity.iter().enumerate() {
            if v > 0. {
                let x = i as f32 * bin;
                let h = (3. + v * 15.) * u;
                let color = if x + bin > start && x < start + thumb {
                    self.accent
                } else {
                    self.dim.alpha(0.4)
                };
                overview = overview.rect([x, (height - h) / 2., bin * 0.76, h], color);
            }
        }
        // Keep the song position visible even when the user scrolls away from it.
        let cursor = project(s.position);
        let head = (8. * u).min(width);
        let line = (2. * u).min(width);
        overview = overview
            .rect(
                [
                    (cursor - line / 2.).clamp(0., width - line),
                    0.,
                    line,
                    height,
                ],
                self.ink,
            )
            .rect(
                [
                    (cursor - head / 2.).clamp(0., width - head),
                    0.,
                    head,
                    4. * u,
                ],
                self.ink,
            );
        el().key("song-overview")
            .help("Drag to move the visible timeline. The vertical marker shows the playhead; the line below shows the loop range.")
            .role("slider")
            .focusable(true)
            .label("Visible timeline start, in bars")
            .a11y_value(format!(
                "Bar {:.2} of {}",
                1. + s.left / BAR,
                (s.song.end / BAR) as u32
            ))
            .range_value((1. + s.left / BAR) as f64, 1., (1. + max / BAR) as f64)
            .range_step((step / BAR) as f64)
            .focus_ring(2., 1., self.accent)
            .size(width, height)
            .radius(4. * u)
            .fill(self.bg)
            .child(
                canvas(overview.view_box(width, height))
                    .size(width, height)
                    .absolute(0., 0.),
            )
            .child(
                el().size(thumb, height)
                    .absolute(start, 0.)
                    .border(1.5, self.accent)
                    .radius(3. * u)
                    .fill(self.accent.alpha(0.09)),
            )
            .on_step(move |s: &mut Studio, d, tx| {
                s.left = (s.left + d as f32 * step).clamp(0., max);
                tx.instant();
            })
            .on_step_limit(move |s: &mut Studio, end, tx| {
                s.left = if end { max } else { 0. };
                tx.instant();
            })
            .on_set_value(move |s: &mut Studio, bar, tx| {
                s.left = ((bar as f32 - 1.) * BAR).clamp(0., max);
                tx.instant();
            })
            .on_drag(move |s: &mut Studio, d, tx| {
                if d.phase == rune::Phase::Down {
                    let grab = if (start..=start + thumb).contains(&d.x) {
                        d.x - start
                    } else {
                        thumb / 2.
                    };
                    d.set_data_xy([s.left, grab]);
                }
                let [original, grab] = d.data_xy();
                s.left = if d.cancelled() {
                    original
                } else {
                    ((d.x - grab) / travel).clamp(0., 1.) * max
                };
                tx.instant();
            })
    }

    fn sidebar(&self) -> f32 {
        self.scale
            * match self.style {
                Style::Precision => 192.,
                Style::Instrument => 212.,
                Style::Minimal => 145.,
            }
    }

    pub fn arrangement(&self, s: &Studio, w: f32, h: f32) -> El {
        self.preview().render_arrangement(s, w, h, self)
    }

    fn render_arrangement(&self, s: &Studio, w: f32, h: f32, original: &Palette) -> El {
        let u = self.scale;
        let x = self.sidebar();
        let width = (w - x - 12. * u).max(1.);
        let song = &s.song;
        let tracks = song.doc().tracks();
        let len = song.end / s.zoom as f32;
        let left = s.left;
        let ppt = width / len;
        let ruler = 30. * u;
        let rh = s.lane_height.points(h - ruler, tracks.len(), u);
        let count = ((h - ruler) / rh + 0.001).floor().max(1.) as usize;
        let mut first = s.first.min(tracks.len().saturating_sub(count));
        let take = s.performance_take.progress();
        if let Some(owner) = take.and_then(|take| tracks.iter().position(|t| t.id() == take.track))
        {
            first = first.min(owner).max((owner + 1).saturating_sub(count));
        }
        s.visible_rows.set(count);
        let drop_metrics = ArrangementDropMetrics {
            sidebar: x,
            width,
            ruler,
            row_height: rh,
            first,
            count,
            left,
            ppt,
        };
        let mut body = el()
            .key("arrangement")
            .hit()
            .role("listbox")
            .label("Arrangement: arrows select clips and tracks; Enter seeks to selection; Ctrl+Left and Ctrl+Right seek between clip edges")
            .focusable(true)
            .on_mount(|_: &mut Studio, tx| {
                // Returning from a full page can mount the timeline in the
                // same commit as an explicitly focused dock control.
                if !tx.focus_within("compose-tabs")
                    && !matches!(
                        tx.focused(),
                        Some("compose-forge" | "sounds-user-bank" | "notes-grid" | "sampler-midi-target")
                    )
                {
                    tx.focus("arrangement", false);
                }
            })
            .focus_ring(2., -2., self.accent)
            .pointer_buttons([rune::PointerButton::Secondary])
            .on_drag(|_: &mut Studio, _: &mut rune::Drag, _: &mut rune::Tx| {
                // Declaring the secondary button lets Rune distinguish a
                // right-click from a right-drag; arrangement panning/marquee
                // gestures remain free to use the primary button.
            })
            .on_secondary_press_local(move |s: &mut Studio, point, tx| {
                if point.x < x || point.x >= x + width || point.y < ruler {
                    return;
                }
                let row = first + ((point.y - ruler).max(0.) / rh).floor() as usize;
                let lane = (row < s.song.doc().tracks().len()).then_some(row);
                let tick = (left + (point.x - x).clamp(0., width) / ppt)
                    .round()
                    .max(0.) as i64;
                ctxmenu::open(
                    s,
                    ctxmenu::Surface::Arrange,
                    ctxmenu::Target::Empty { lane, tick },
                    [point.x, point.y],
                    "arrangement",
                    tx,
                );
            })
            .on_wheel(move |s: &mut Studio, ev, tx| {
                if ev.cancelled {
                    return false;
                }
                // Moving hundreds of clips independently on springs leaves the
                // painted notes behind their ruler. Commit this viewport as a unit.
                tx.instant();
                let before = (s.first, s.zoom, s.left);
                if (ev.mods.ctrl || ev.mods.cmd) && ev.dy != 0. {
                    s.zoom_at(ev.dy > 0., Some(((ev.x - x) / width).clamp(0., 1.)));
                } else if ev.mods.shift || ev.dx.abs() > ev.dy.abs() {
                    let dx = if ev.dx != 0. { ev.dx } else { ev.dy };
                    let span = s.song.end / s.zoom as f32;
                    s.left = (s.left - dx * span / width).clamp(0., s.song.end - span);
                } else {
                    s.scroll_remainder -= ev.ticks.unwrap_or(ev.dy / rh);
                    let rows = s.scroll_remainder.trunc() as isize;
                    s.scroll_remainder -= rows as f32;
                    s.scroll(rows);
                }
                if before == (s.first, s.zoom, s.left) {
                    // Sub-row wheel deltas only update the accumulator.
                    tx.live_only();
                }
                true
            })
            .on_key(move |s: &mut Studio, ev, tx| {
                // Escape returns focus to the nested Add Track button. Leave
                // Tab to Rune and never interpret its keys as timeline edits.
                if tx.focused() == Some(super::menus::ADD_TRACK_TRIGGER) {
                    return false;
                }
                if ev.key == rune::Key::Tab
                    && !ev.mods.shift
                    && !ev.mods.cmd
                    && !ev.mods.alt
                    && s.page == super::Page::Arrange
                {
                    super::bottom::toggle(s);
                    tx.instant();
                    return true;
                }
                // Rune can report cmd together with physical Ctrl. Never
                // let a shortcut intended for Notes move an arrangement
                // clip after focus changes, even on a repeated key-down.
                if matches!(ev.key, rune::Key::Left | rune::Key::Right | rune::Key::Up | rune::Key::Down)
                    && (ev.mods.ctrl || ev.mods.cmd || ev.mods.logo)
                {
                    if matches!(ev.key, rune::Key::Left | rune::Key::Right)
                        && ev.mods.ctrl && !ev.mods.alt && !ev.mods.shift && !ev.mods.logo {
                        seek_edge(s, ev.key == rune::Key::Right, tx);
                        return true;
                    }
                    return false;
                }
                let tracks = s.song.doc().tracks();
                if tracks.is_empty() {
                    return false;
                }
                let last = tracks[s.track].clips().len().saturating_sub(1);
                match ev.key {
                    rune::Key::Up | rune::Key::Down | rune::Key::Left | rune::Key::Right
                        if s.page == super::Page::Edit && !ev.mods.alt =>
                    {
                        let Some(id) = s.selected().map(|c| c.id()) else {
                            return false;
                        };
                        let (row, dx) = match ev.key {
                            rune::Key::Up => (s.track.saturating_sub(1), 0),
                            rune::Key::Down => ((s.track + 1).min(tracks.len() - 1), 0),
                            rune::Key::Left => (s.track, -s.drag_step()),
                            _ => (s.track, s.drag_step()),
                        };
                        s.move_to(id, s.track, row, dx);
                    }
                    rune::Key::PageUp if ev.mods.alt => s.select_track(0),
                    rune::Key::PageDown if ev.mods.alt => s.select_track(tracks.len() - 1),
                    rune::Key::Home if ev.mods.alt => s.select_clip(s.track, 0),
                    rune::Key::End if ev.mods.alt => s.select_clip(s.track, last),
                    rune::Key::Home => {
                        s.seek(0);
                        s.left = 0.;
                    }
                    rune::Key::End => {
                        let end = tracks
                            .iter()
                            .flat_map(|t| t.clips())
                            .map(|c| c.end().get())
                            .max()
                            .unwrap_or(0);
                        s.seek(end);
                        s.left = s.song.end - len;
                    }
                    rune::Key::Left => s.select_clip(s.track, s.clip.saturating_sub(1)),
                    rune::Key::Right => s.select_clip(s.track, (s.clip + 1).min(last)),
                    rune::Key::Up => s.select_track(s.track.saturating_sub(1)),
                    rune::Key::Down => s.select_track((s.track + 1).min(tracks.len() - 1)),
                    rune::Key::Enter => {
                        if let Some(c) = tracks[s.track].clips().get(s.clip) {
                            s.seek(c.start().get());
                        }
                        return true;
                    }
                    _ => return false,
                }
                s.first = first.min(s.track).max((s.track + 1).saturating_sub(count));
                tx.instant();
                true
            })
            .size(w, h)
            .clip_soft(0.)
            .fill(self.bg)
            .accepts_payload(|s: &Studio, payload| {
                matches!(s.page, super::Page::Arrange | super::Page::Edit)
                    && !s.performance_take.active()
                    && (payload.is::<super::browser::BrowserFileDrag>()
                        || payload.is::<super::sampler::PadDrag>()
                        || payload.is::<super::browser::BrowserForgeDrag>())
            })
            .on_payload_hover(move |s: &mut Studio, hover, _tx: &mut rune::Tx| {
                if hover.left() || s.performance_take.active() {
                    s.edit.file_drop = None;
                    #[cfg(feature = "workspace-experimental")]
                    clear_file_drop_overlay(s);
                    return;
                }
                let Some(point) = hover.point() else {
                    return;
                };
                let mut target = browser_file_drop_target(
                    s.song.doc().tracks().len(),
                    s.track,
                    point.x,
                    point.y,
                    drop_metrics,
                );
                if hover.payload().is::<super::sampler::PadDrag>() {
                    if target.lane.is_none() || point.x < drop_metrics.sidebar || point.y < drop_metrics.ruler {
                        s.edit.file_drop = None;
                        #[cfg(feature = "workspace-experimental")]
                        clear_file_drop_overlay(s);
                        return;
                    }
                    target.tick = pad_tick(s,target.tick);
                }
                if hover.payload().is::<super::browser::BrowserForgeDrag>() {
                    target.kind = super::edit::FileDropKind::ForgePreset;
                }
                // U09: describe the real in-app payload and resolved target
                // honestly. Forge presets over blank space and unsupported
                // audio files stay visible as refusing targets instead of
                // silently disappearing or borrowing the lane highlight.
                #[cfg(feature = "workspace-experimental")]
                let payload_ok = match drop_payload_info(&hover) {
                    Some(info) => {
                        sync_file_drop_overlay(s, &info, target);
                        info.audio_supported
                    }
                    None => {
                        clear_file_drop_overlay(s);
                        false
                    }
                };
                #[cfg(feature = "workspace-experimental")]
                let invalid =
                    (target.kind == super::edit::FileDropKind::ForgePreset && target.lane.is_none())
                        || !payload_ok;
                #[cfg(not(feature = "workspace-experimental"))]
                let invalid =
                    target.kind == super::edit::FileDropKind::ForgePreset && target.lane.is_none();
                if invalid {
                    s.edit.file_drop = None;
                    return;
                }
                if s.edit.file_drop != Some(target) {
                    s.edit.file_drop = Some(target);
                }
            })
            .on_payload_drop_as(
                move |s: &mut Studio, drag: &super::sampler::PadDrag, point: rune::PointerEvent, tx: &mut rune::Tx| {
                    let target = browser_file_drop_target(s.song.doc().tracks().len(),s.track,point.x,point.y,drop_metrics);
                    s.edit.file_drop = None;
                    #[cfg(feature = "workspace-experimental")]
                    clear_file_drop_overlay(s);
                    let lane = target.lane.filter(|_| point.x >= drop_metrics.sidebar && point.y >= drop_metrics.ruler);
                    drag.place(s, lane, pad_tick(s,target.tick));
                    tx.instant();
                },
            )
            .on_payload_drop_as(
                move |s: &mut Studio,
                      drag: &super::browser::BrowserFileDrag,
                      point: rune::PointerEvent,
                      tx: &mut rune::Tx| {
                    let target = browser_file_drop_target(
                        s.song.doc().tracks().len(),
                        s.track,
                        point.x,
                        point.y,
                        drop_metrics,
                    );
                    s.edit.file_drop = None;
                    #[cfg(feature = "workspace-experimental")]
                    clear_file_drop_overlay(s);
                    super::browser::start_row_import(
                        s,
                        &drag.path,
                        drag.project,
                        target.lane,
                        target.tick,
                        super::browser::ImportDestination::Arrange,
                    );
                    tx.instant();
                },
            )
            .on_payload_drop_as(
                move |s: &mut Studio,
                      drag: &super::browser::BrowserForgeDrag,
                      point: rune::PointerEvent,
                      tx: &mut rune::Tx| {
                    let target = browser_file_drop_target(
                        s.song.doc().tracks().len(),
                        s.track,
                        point.x,
                        point.y,
                        drop_metrics,
                    );
                    s.edit.file_drop = None;
                    #[cfg(feature = "workspace-experimental")]
                    clear_file_drop_overlay(s);
                    super::browser_forge::apply_drop(s, drag.preset, target.lane);
                    tx.instant();
                },
            )
            .child(super::menus::add_track_button(s, self).absolute(5. * u, 3. * u));
        // Share the existing ruler gutter; never move lanes or their drop targets.
        let range = format!(
            "{:02}–{:02} / {:02}",
            first + usize::from(!tracks.is_empty()),
            (first + count).min(tracks.len()),
            tracks.len()
        );
        let room = ((x / u - 112.) / 7.) as usize;
        let count_label = if range.chars().count() <= room {
            range
        } else {
            short(&tracks.len().to_string(), room)
        };
        body = body.child(
            self.label(count_label, 10., 700., self.dim)
                .absolute(107. * u, 9. * u),
        );
        body = body.child(
            el().key("ruler")
                .help("Click to seek. Drag to select a time range on the current grid.")
                .size(width, ruler)
                .absolute(x, 0.)
                .on_drag(move |s: &mut Studio, d, tx| {
                    crate::timeline_tools::ruler(s, d, left, width, ppt);
                    tx.instant();
                }),
        );
        let mut lines = Shape::new();
        let step = ((30. * u / (BAR * ppt)).ceil() as usize)
            .max(1)
            .next_power_of_two();
        for bar in (((left / BAR).ceil() as usize).next_multiple_of(step)
            ..((left + len) / BAR).ceil() as usize)
            .step_by(step)
        {
            let bx = (bar as f32 * BAR - left) * ppt;
            if bx < 0. || bx >= width {
                continue;
            }
            let strong = bar % 4 == 0;
            if strong {
                lines = lines.rect(
                    [bx, 0., (4. * BAR * ppt).min(width - bx), 2. * u],
                    self.accent.alpha(0.54),
                );
            }
            if strong {
                lines = lines.rect(
                    [bx, ruler, (BAR * ppt * 4.).min(width - bx), h - ruler],
                    self.panel.alpha(if bar % 8 == 0 { 0.42 } else { 0.1 }),
                );
            }
            lines = lines.rect(
                [bx, 0., if strong { 1.5 } else { 1. }, h],
                if strong {
                    self.dim.alpha(0.34)
                } else {
                    self.grid.alpha(0.65)
                },
            );
            if bx + 21. * u < width {
                body = body.child(
                    self.label(
                        (bar + 1).to_string(),
                        if strong { 13. } else { 11. },
                        if strong { 750. } else { 550. },
                        if strong { self.accent } else { self.dim },
                    )
                    .key(format!("bar-{bar}"))
                    .role("button")
                    .label(format!("Seek to bar {}", bar + 1))
                    .focusable(false)
                    .focus_ring(2., 0., self.accent)
                    .on_press(move |s: &mut Studio| s.seek((bar as f32 * BAR) as i64))
                    .size(24. * u, 24. * u)
                    .absolute(x + bx + 4. * u, 6. * u),
                );
            }
        }
        if let Some(span) = crate::timeline_tools::highlight(s) {
            let a = ((span.start as f32 - left) * ppt).clamp(0., width);
            let b = ((span.end as f32 - left) * ppt).clamp(0., width);
            if b > a {
                lines = lines.rect([a, 0., b - a, ruler - 4. * u], self.accent.alpha(0.26));
            }
        }
        if let Some((a, b)) = song.doc().loop_range() {
            let from = ((a.get() as f32 - left) * ppt).clamp(0., width);
            let to = ((b.get() as f32 - left) * ppt).clamp(0., width);
            if to > from {
                lines = lines.rect(
                    [from, ruler - 3. * u, to - from, 2. * u],
                    self.accent
                        .alpha(if song.doc().loop_enabled() { 1. } else { 0.35 }),
                );
            }
        }
        body = body.child(
            canvas(lines.view_box(width, h))
                .size(width, h)
                .absolute(x, 0.),
        );
        // Same verified media, projection and ink => identical source geometry.
        // Only share the non-interactive canvas leaf in this view build. Never
        // retain audio, a handler or a shape across changes to the document.
        let mut waveforms = std::collections::HashMap::new();
        let mix = arrange_mix::Mix::new(&song.ctl);
        s.lane_meters.begin_frame();
        for (row, (i, t)) in tracks
            .iter()
            .enumerate()
            .skip(first)
            .take(count)
            .enumerate()
        {
            let y = ruler + row as f32 * rh;
            let color = lane_colour(t, i);
            let chosen = i == s.track;
            let strips = envelopes::Strips::new(t, drop_metrics, u);
            // The envelope renderer deliberately lifts track colours for dark
            // paper. Keep its sidebar and traces together on that paper.
            let gutter = if self.theme == Some(theme::Theme::LightStudio) && strips.height() > 0. {
                original
            } else {
                self
            };
            let header_h = rh - strips.label_height();
            let show_mix = header_h >= 38. * u;
            let tall = header_h >= 53. * u;
            let show_fx = show_mix && self.style != Style::Minimal;
            let show_pan = tall && show_fx;
            // Keep the name above the controls even in a 38-point row. FX
            // moves up beside it only when pan needs the lower row. With
            // automation labels there may only be room for one line.
            let switches_x = x - if s.page == crate::Page::Arrange {
                79.
            } else {
                53.
            } * u;
            let mid = header_h * 0.5;
            let (name_y, controls_y, control_h) = if tall {
                (mid - 22. * u, mid + u, 24. * u)
            } else if show_mix {
                (mid - 19. * u, mid - 2. * u, 20. * u)
            } else {
                (mid - 8. * u, mid - 10. * u, 20. * u)
            };
            let name_end = if !show_mix {
                switches_x - 4. * u
            } else if show_pan {
                x - 42. * u
            } else {
                x - 4. * u
            };
            let track_id = t.id();
            let session = s.session_id;
            let mut header = el()
                .key(format!("track-{}", t.id()))
                .absolute(0., y)
                .size(x - 1., rh - 1.)
                .role("button")
                .label(if chosen {
                    format!("Selected track {:02} · {}", i + 1, t.name())
                } else {
                    format!("Track {:02} · {}", i + 1, t.name())
                })
                .focusable(false)
                .focus_selected(chosen)
                .focus_ring(2., -2., gutter.accent)
                .fill(if chosen {
                    gutter.panel.mix(gutter.accent, 0.06)
                } else {
                    gutter.panel
                })
                .hover_fill(gutter.grid)
                .hover_motion(hover_enter(), hover_exit())
                .pointer_buttons([rune::PointerButton::Secondary])
                .on_drag(|_: &mut Studio, _: &mut rune::Drag, _: &mut rune::Tx| {
                    // Presence of the drag handler makes a right-drag cancel
                    // the context press at the platform-standard slop.
                })
                .on_secondary_press_local(move |s: &mut Studio, point, tx| {
                    s.select_track(i);
                    ctxmenu::open(
                        s,
                        ctxmenu::Surface::Arrange,
                        ctxmenu::Target::Track,
                        [point.x, y + point.y],
                        "arrangement",
                        tx,
                    );
                })
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                    if s.session_id != session
                        || !s
                            .song
                            .doc()
                            .tracks()
                            .get(i)
                            .is_some_and(|track| track.id() == track_id)
                    {
                        return;
                    }
                    s.select_track(i);
                    if tx.press_clicks() == 2
                        && !s.performance_take.active()
                        && !s.record.active()
                        && !s.midiin.active()
                        && !s.automation.active()
                        && !crate::forge::pending(s)
                    {
                        s.switch(crate::Page::Tracks);
                        if s.page == crate::Page::Tracks {
                            crate::tracks::begin_rename(s, track_id);
                        }
                        return;
                    }
                    tx.instant();
                    tx.focus("arrangement", false);
                })
                .help(format!(
                    "{} · Select track · Double-click to rename or choose a colour",
                    t.name()
                ))
                .child(el().size(3. * u, rh - 1.).fill(color).absolute(0., 0.))
                .child(
                    el().key(format!("lane-number-{track_id}"))
                        .size(18. * u, 16. * u)
                        .radius(4. * u)
                        .center()
                        .fill(if chosen { gutter.accent } else { gutter.bg })
                        .absolute(10. * u, name_y)
                        .child(gutter.label(
                            format!("{:02}", i + 1),
                            if i >= 99 { 9. } else { 11. },
                            700.,
                            if chosen {
                                gutter.bg
                            } else if gutter.theme.is_some() {
                                gutter.accent
                            } else {
                                lift(color, 0.28)
                            },
                        )),
                )
                .child(
                    mix.name(gutter, t)
                        .size(name_end - 32. * u, 16. * u)
                        .truncate()
                        .absolute(32. * u, name_y),
                );
            let mut controls = Vec::with_capacity(6);
            if show_mix {
                let left = if show_fx && !show_pan { 30. } else { 11. } * u;
                let end = switches_x
                    - if show_pan {
                        45.
                    } else if show_fx {
                        32.
                    } else {
                        2.
                    } * u;
                controls.push((
                    "Volume",
                    true,
                    gutter
                        .channel_value(s, t, false, [end - left, control_h])
                        .absolute(left, controls_y),
                ));
                if show_pan {
                    controls.push((
                        "Pan",
                        true,
                        gutter
                            .channel_value(s, t, true, [39. * u, control_h])
                            .absolute(switches_x - 42. * u, controls_y),
                    ));
                }
                header = header.child(gutter.lane_meter(s, track_id, header_h));
            }
            if header_h >= 22. * u {
                gutter.channel_switches(&mut controls, s, t, [switches_x, controls_y, control_h]);
            }
            if show_fx {
                let (fx_x, fx_y, fx_w) = if show_pan {
                    (x - 38. * u, name_y - 2. * u, 34. * u)
                } else {
                    (switches_x - 30. * u, controls_y, 28. * u)
                };
                controls.push((
                    "fx",
                    true,
                    el().center()
                        .radius(3. * u)
                        .fill(gutter.bg)
                        .hover_fill(gutter.control_hover())
                        .child(gutter.label(
                            if t.devices().is_empty() {
                                "FX".to_owned()
                            } else if t.devices().len() > 9 {
                                "FX 9+".to_owned()
                            } else {
                                format!("FX {}", t.devices().len())
                            },
                            10.,
                            700.,
                            if t.devices().is_empty() {
                                gutter.dim
                            } else {
                                gutter.accent
                            },
                        ))
                        .key(format!("lane-fx-{}", t.id()))
                        .role("button")
                        .label(format!(
                            "Effects for {} · {} devices",
                            t.name(),
                            t.devices().len()
                        ))
                        .help(format!("Select {} and open the device rack", t.name()))
                        .focusable(true)
                        .press_on_return()
                        .focus_ring(2., -2., gutter.accent)
                        .size(fx_w, 20. * u)
                        .on_press(move |s: &mut Studio, _: &mut rune::Tx| {
                            if s.session_id == session
                                && s.song
                                    .doc()
                                    .tracks()
                                    .get(i)
                                    .is_some_and(|t| t.id() == track_id)
                                && !s.performance_take.active()
                                && !s.record.active()
                                && !crate::forge::pending(s)
                            {
                                s.select_track(i);
                                crate::bottom::select(s, crate::layout::BottomTab::Devices);
                            }
                        })
                        .absolute(fx_x, fx_y),
                ));
            }
            header = crate::timeline_tools::DockRow::Channel(track_id).mount(s, header, controls);
            body = body.child(header).child(
                el().size(width, 1.)
                    .absolute(x, y + rh - 1.)
                    .fill(self.grid),
            );
            // Behind clips and envelopes: let Rune suppress a press after drag travel.
            body = body.child(
                el().key(format!("lane-{}", t.id()))
                    .absolute(x, y)
                    .size(width, rh)
                    .focusable(false)
                    .on_drag(|_: &mut Studio, _: &mut rune::Drag, _: &mut rune::Tx| {})
                    .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                        let Some(point) = tx.press_point() else {
                            return;
                        };
                        let mods = tx.mods();
                        if mods.alt || mods.shift || mods.ctrl || mods.cmd || tx.press_clicks() > 1
                        {
                            return;
                        }
                        let step = s.drag_step();
                        let tick = ((left + point.x.clamp(0., width) / ppt) / step as f32).round()
                            as i64
                            * step;
                        s.select_track(i);
                        s.seek(tick);
                        if s.notice.is_empty() {
                            s.position = tick;
                            s.cursor_position();
                        }
                        tx.instant();
                        tx.focus("arrangement", false);
                    }),
            );
            let mut visible = Vec::new();
            song.index.query(
                i..i + 1,
                left.floor() as i64..(left + len).ceil() as i64,
                |span| visible.push(span.clip),
            );
            for j in visible {
                let c = &t.clips()[j];
                let start = (c.start().get() as f32 - left) * ppt;
                let end = (c.end().get() as f32 - left) * ppt;
                if end <= 0. || start >= width {
                    continue;
                }
                let span = (end.min(width) - start.max(0.)).max(1.);
                let compact = span < 16. * u;
                let onset = span < 4. * u;
                let cw = if compact {
                    span
                } else {
                    span - (span * 0.04).min(2. * u)
                };
                let ch = rh - 6. * u;
                let selected = (chosen && j == s.clip) || s.edit.group.contains(&c.id());
                let solid = self.style == Style::Instrument && self.theme.is_none();
                let radius = if compact {
                    0.
                } else {
                    (match self.style {
                        Style::Precision => 3.,
                        Style::Instrument => 6.,
                        Style::Minimal => 0.,
                    }) * u
                };
                // Resolve document colours in linear light. Leave contrast headroom
                // for 8-bit output and preserve hue even on unusual project colours.
                let tint = if self.theme.is_some() {
                    self.accent
                } else {
                    lift(color, 0.32)
                };
                let base = if onset {
                    if selected { self.ink } else { tint }
                } else if self.theme.is_some() {
                    if selected {
                        self.grid
                    } else {
                        self.tokens.raised
                    }
                } else if solid {
                    lift(
                        self.panel.mix(color, if selected { 0.95 } else { 0.68 }),
                        0.23,
                    )
                } else if self.style == Style::Minimal {
                    self.bg
                } else {
                    self.panel.mix(
                        color,
                        if selected {
                            0.22_f32.min(0.135 / color.luminance().max(0.01))
                        } else {
                            0.07
                        },
                    )
                };
                let fg = if solid {
                    self.bg
                } else if selected || self.theme.is_some() {
                    self.ink
                } else {
                    lift(color.mix(self.ink, 0.22), 0.34)
                };
                let clip_id = c.id();
                let editable = !s.song.ctl.track_locked(t.id()).unwrap_or(true)
                    && !rizz_engine::freeze::is_frozen(t);
                let item_x = x + start.max(0.);
                let item_y = y + 3. * u;
                let mut item = el()
                    .key(format!("clip-{}", c.id()))
                    .size(cw, ch)
                    .absolute(item_x, item_y)
                    .radius(radius)
                    .fill(base)
                    .clip_soft(radius)
                    .role("option")
                    .label(format!(
                        "{}: {}, bar {:.2}, {:.2} bars",
                        t.name(),
                        c.name(),
                        1. + c.start().get() as f32 / BAR,
                        c.length().get() as f32 / BAR
                    ))
                    .focus_selected(selected)
                    .focusable(false)
                    .focus_ring(2., -2., self.ink)
                    .hover_motion(hover_enter(), hover_exit())
                    .hover_fill(if solid || onset {
                        base.mix(self.ink, 0.12)
                    } else {
                        base.mix(self.bg, 0.25)
                    })
                    .pointer_buttons([rune::PointerButton::Secondary])
                    .on_secondary_press_local(move |s: &mut Studio, point, tx| {
                        open_clip_menu(s, tx, i, j, clip_id, [item_x + point.x, item_y + point.y]);
                    })
                    .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                        s.select_clip(i, j);
                        tx.instant();
                        tx.focus("arrangement", false);
                    })
                    .on_press_with(
                        rune::Mods::SHIFT,
                        move |s: &mut Studio, tx: &mut rune::Tx| {
                            if let Some(id) = s.selected().map(|c| c.id()) {
                                s.edit.group.insert(id);
                                if !s.edit.group.insert(clip_id) && clip_id != id {
                                    s.edit.group.remove(&clip_id);
                                }
                                s.notice.clear();
                            } else {
                                s.select_clip(i, j);
                            }
                            tx.instant();
                            tx.focus("arrangement", false);
                        },
                    )
                    .on_drag(move |s: &mut Studio, d, tx| {
                        if tx.button() == rune::PointerButton::Secondary {
                            // The secondary button exists here only so travel
                            // past the click slop suppresses the context menu;
                            // it never starts a clip move.
                            return;
                        }
                        tx.instant();
                        s.edit.ghost = None;
                        if d.phase == rune::Phase::Down {
                            if d.press_mods().alt {
                                // Alt-drag slips the source window inside the
                                // media instead of moving the clip. Like every
                                // arrangement gesture the document is never
                                // written while the pointer travels; the
                                // waveform itself slides with the pointer.
                                s.edit.drag = None;
                                s.edit.slip_drag = super::edit::ClipSlip::begin(s, clip_id, i);
                            } else {
                                s.edit.slip_drag = None;
                                s.edit.drag = super::edit::ClipDrag::begin(s, clip_id, i);
                            }
                            return;
                        }
                        if s.edit.slip_drag.is_some() {
                            let Some(mut slip) = s.edit.slip_drag.take() else {
                                return;
                            };
                            if d.cancelled() || !slip.valid(s, clip_id) {
                                return;
                            }
                            if d.dx.abs() <= 4. {
                                if d.phase != rune::Phase::Up {
                                    s.edit.slip_drag = Some(slip);
                                }
                                return;
                            }
                            // The content follows the pointer: dragging right
                            // moves the audio later inside the fixed window,
                            // which is earlier material — a negative delta.
                            let raw = -((d.dx / ppt).round() as i64);
                            slip.slide(raw);
                            if d.phase == rune::Phase::Up {
                                slip.commit(s);
                                tx.focus("arrangement", false);
                            } else {
                                s.edit.slip_drag = Some(slip);
                            }
                            return;
                        }
                        let Some(drag) = s.edit.drag.take() else {
                            return;
                        };
                        if d.cancelled() || !drag.valid(s, clip_id) {
                            return;
                        }
                        if d.dx.abs().max(d.dy.abs()) <= 4. {
                            if d.phase != rune::Phase::Up {
                                s.edit.drag = Some(drag);
                            }
                            return;
                        }
                        let grid = if d.press_mods().shift {
                            1
                        } else {
                            s.drag_step()
                        };
                        let delta =
                            ((d.dx / ppt / grid as f32).round() as i64).saturating_mul(grid);
                        let target = i.saturating_add_signed((d.dy / rh).round() as isize).clamp(
                            first,
                            (first + count)
                                .min(s.song.doc().tracks().len())
                                .saturating_sub(1)
                                .max(first),
                        );
                        let (delta, rows) = drag.bounded(delta, target as isize - i as isize);
                        if d.phase == rune::Phase::Up {
                            drag.commit(s, delta, rows);
                            tx.focus("arrangement", false);
                        } else {
                            s.edit.ghost = Some(
                                drag.spans
                                    .iter()
                                    .filter_map(|&(lane, a, b)| {
                                        let row = lane.saturating_add_signed(rows);
                                        let lo = (((a + delta) as f32 - left) * ppt).max(0.);
                                        let hi = (((b + delta) as f32 - left) * ppt).min(width);
                                        if row < first || row >= first + count || hi <= lo {
                                            return None;
                                        }
                                        Some([
                                            x + lo,
                                            ruler + (row - first) as f32 * rh + 3. * u,
                                            (hi - lo).max(1.),
                                            ch,
                                        ])
                                    })
                                    .collect(),
                            );
                            s.edit.drag = Some(drag);
                        }
                    });
                if onset {
                    body = body.child(item);
                    continue;
                }
                if compact {
                    item = item.child(el().absolute(0., 0.).size(1., ch).fill(if solid {
                        fg
                    } else {
                        tint
                    }));
                }
                let title = if cw > 42. * u { 17. * u } else { 4. * u };
                if cw > 42. * u {
                    item = item.child(
                        self.label(
                            short(c.name(), ((cw / u - 10.) / 6.3) as usize),
                            10.5,
                            680.,
                            fg,
                        )
                        .absolute(5. * u, 3. * u),
                    );
                }
                if !solid {
                    item = item.child(el().absolute(0., 0.).size(cw, 1.6 * u).fill(color));
                }
                if selected {
                    item = item.border(1.5, self.ink);
                    item = item.child(
                        el().absolute(0., ch - 2. * u)
                            .size(cw, 2. * u)
                            .fill(self.accent),
                    );
                }
                // Reserve ink only: clip, trim and ghost geometry still span the full row.
                let ch_art = (ch - title - 3. * u - strips.height()).max(2.);
                let midi = (compact || self.theme.is_some()) && !song.events(c).is_empty();
                let fg = self.signal(midi, fg);
                let plot = Plot {
                    note_alpha_floor: self.note_alpha_floor(),
                    width: cw,
                    height: ch_art,
                    ppt: ppt * cw / span,
                    offset: start.min(0.) * cw / span,
                    device_scale: self.device_scale,
                    fg,
                };
                // While a slip gesture travels, the waveform renders the
                // preview window — the content visibly slides inside the
                // fixed clip — without the document ever being written.
                let slip = s
                    .edit
                    .slip_drag
                    .as_ref()
                    .filter(|drag| drag.clip() == clip_id);
                let slipped;
                let c: &Clip = if let Some(drag) = slip {
                    slipped = (**c)
                        .clone()
                        .with_source_offset(rizz_core::Samples(drag.preview_offset()))
                        .unwrap_or_else(|_| (**c).clone());
                    &slipped
                } else {
                    c
                };
                let build = || {
                    let shape = marks(song, c, Shape::new(), plot, false);
                    canvas(shape.view_box(cw, ch_art))
                        .size(cw, ch_art)
                        .absolute(0., title)
                };
                let leaf = if compact && !midi {
                    let key = (
                        c.media(),
                        c.source_offset().get(),
                        c.length().get(),
                        [cw, ch_art, plot.ppt, plot.offset, fg.r, fg.g, fg.b, fg.a]
                            .map(f32::to_bits),
                    );
                    waveforms.entry(key).or_insert_with(build).clone()
                } else {
                    build()
                };
                item = item.child(leaf);
                if let Some(drag) = slip {
                    item = item.child(
                        self.label(
                            format!(
                                "slip {:+} · at sample {}",
                                drag.shift_samples(),
                                drag.preview_offset()
                            ),
                            10.5,
                            680.,
                            self.accent,
                        )
                        .key(format!("clip-slip-feedback-{}", c.id()))
                        .absolute(5. * u, ch - 15. * u),
                    );
                }
                let grips_exposed = cw >= 24. * u && editable;
                // Fade overlay: the committed fade regions are always drawn
                // when present, and while a fade gesture travels the same
                // drawing follows the preview lengths — what the pointer
                // shows is exactly what release commits. Corner triangles
                // mark the drag handles whenever the grips are exposed.
                let preview_fades = s
                    .edit
                    .fade_drag
                    .as_ref()
                    .filter(|drag| drag.clip() == clip_id)
                    .map(|drag| drag.lengths());
                let (fade_in_len, fade_out_len) =
                    preview_fades.unwrap_or((c.fade_in().get(), c.fade_out().get()));
                if grips_exposed || fade_in_len > 0 || fade_out_len > 0 {
                    let mut overlay = Shape::new();
                    let plot_top = title;
                    let plot_bottom = title + ch_art;
                    let active = preview_fades.is_some();
                    let zone = fg.alpha(0.16);
                    let slope = if active {
                        self.accent
                    } else if self.theme.is_some() {
                        self.tokens.tracks[2]
                    } else {
                        fg.alpha(0.85)
                    };
                    if fade_in_len > 0 {
                        let x0 = plot.offset;
                        let x1 = fade_in_len as f32 * plot.ppt + plot.offset;
                        overlay = overlay
                            .fill([[x0, plot_top], [x1, plot_top], [x0, plot_bottom]], zone)
                            .stroke([[x0, plot_bottom], [x1, plot_top]], 1.4 * u, slope);
                    }
                    if fade_out_len > 0 {
                        let x2 = (c.length().get() - fade_out_len) as f32 * plot.ppt + plot.offset;
                        let x3 = c.length().get() as f32 * plot.ppt + plot.offset;
                        overlay = overlay
                            .fill([[x2, plot_top], [x3, plot_top], [x3, plot_bottom]], zone)
                            .stroke([[x2, plot_top], [x3, plot_bottom]], 1.4 * u, slope);
                    }
                    if grips_exposed {
                        let tri = 7. * u;
                        let hint = fg.alpha(0.55);
                        overlay = overlay
                            .fill([[0., 0.], [tri, 0.], [0., tri]], hint)
                            .fill([[cw, 0.], [cw - tri, 0.], [cw, tri]], hint);
                    }
                    item = item.child(
                        canvas(overlay.view_box(cw, ch))
                            .key(format!("clip-fades-{}", c.id()))
                            .size(cw, ch)
                            .absolute(0., 0.),
                    );
                }
                // Desktop edge trimming: the outer few points of a clip are
                // resize grips. The move gesture still owns the middle of the
                // clip; the grips preview one bounded trim and commit a single
                // undoable trim command on release.
                if grips_exposed {
                    let grip = (8. * u).min(cw * 0.25);
                    let clip_name = c.name().to_owned();
                    let clip_row = i;
                    let clip_index = j;
                    for (edge, suffix, edge_x) in [
                        (rizz_core::edit::TrimEdge::Start, "start", 0.),
                        (rizz_core::edit::TrimEdge::End, "end", cw - grip),
                    ] {
                        // Names must stay unique across clips that share a
                        // title: position text disambiguates them in the
                        // accessibility tree.
                        let grip_name = format!(
                            "Trim {} of {}: {}, bar {:.2}",
                            if suffix == "start" { "start" } else { "end" },
                            t.name(),
                            clip_name,
                            1. + c.start().get() as f32 / BAR
                        );
                        item = item.child(
                            el().key(format!("trim-clip-{}-{suffix}", c.id()))
                                .absolute(edge_x, 0.)
                                .size(grip, ch)
                                .hit()
                                .cursor(rune::Cursor::ResizeEw)
                                .role("button")
                                .label(format!(
                                    "{grip_name}. Drag horizontally to resize the clip edge."
                                ))
                                .focusable(false)
                                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                                    s.select_clip(clip_row, clip_index);
                                    tx.instant();
                                    tx.focus("arrangement", false);
                                })
                                .pointer_buttons([rune::PointerButton::Primary])
                                .on_drag(move |s: &mut Studio, d, tx| {
                                    tx.instant();
                                    s.edit.ghost = None;
                                    if d.phase == rune::Phase::Down {
                                        s.edit.drag = None;
                                        s.edit.trim_drag = if editable {
                                            super::edit::ClipTrim::begin(s, clip_id, i, edge)
                                        } else {
                                            None
                                        };
                                        return;
                                    }
                                    let Some(trim) = s.edit.trim_drag.take() else {
                                        return;
                                    };
                                    if d.cancelled() || !trim.valid(s, clip_id) {
                                        return;
                                    }
                                    if d.dx.abs() <= 4. {
                                        if d.phase != rune::Phase::Up {
                                            s.edit.trim_drag = Some(trim);
                                        }
                                        return;
                                    }
                                    let grid = if d.press_mods().shift {
                                        1
                                    } else {
                                        s.drag_step()
                                    };
                                    let raw = ((d.dx / ppt / grid as f32).round() as i64)
                                        .saturating_mul(grid);
                                    let delta = trim.bounded(raw);
                                    if d.phase == rune::Phase::Up {
                                        trim.commit(s, delta);
                                        tx.focus("arrangement", false);
                                    } else {
                                        let (a, b) = trim.span(delta);
                                        let row = trim.row();
                                        let lo = (((a as f32) - left) * ppt).max(0.);
                                        let hi = (((b as f32) - left) * ppt).min(width);
                                        s.edit.ghost =
                                            if row >= first && row < first + count && hi > lo {
                                                Some(vec![[
                                                    x + lo,
                                                    ruler + (row - first) as f32 * rh + 3. * u,
                                                    (hi - lo).max(1.),
                                                    ch,
                                                ]])
                                            } else {
                                                Some(Vec::new())
                                            };
                                        s.edit.trim_drag = Some(trim);
                                    }
                                }),
                        );
                    }
                    // Fade handles ride the top corners above the trim grips:
                    // a short horizontal strip each, layered after the trim
                    // grips so the overlap zone belongs to the fade. The
                    // gesture never writes the document while travelling —
                    // the overlay previews the bounded length linked to the
                    // pointer, cancel drops the state with both ends exactly
                    // as they were, and release commits one undoable fade
                    // edit carrying both ends atomically.
                    let fade_h = (12. * u).min(ch * 0.5);
                    for (edge, suffix, edge_x) in [
                        (super::edit::FadeEdge::In, "in", 0.),
                        (super::edit::FadeEdge::Out, "out", cw - grip),
                    ] {
                        let grip_name = format!(
                            "Fade {} of {}: {}, bar {:.2}",
                            if suffix == "in" { "in" } else { "out" },
                            t.name(),
                            clip_name,
                            1. + c.start().get() as f32 / BAR
                        );
                        item = item.child(
                            el().key(format!("fade-clip-{}-{suffix}", c.id()))
                                .absolute(edge_x, 0.)
                                .size(grip, fade_h)
                                .hit()
                                .cursor(rune::Cursor::ResizeEw)
                                .role("button")
                                .label(format!(
                                    "{grip_name}. Drag horizontally to adjust the fade length."
                                ))
                                .focusable(false)
                                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                                    s.select_clip(clip_row, clip_index);
                                    tx.instant();
                                    tx.focus("arrangement", false);
                                })
                                .pointer_buttons([rune::PointerButton::Primary])
                                .on_drag(move |s: &mut Studio, d, tx| {
                                    tx.instant();
                                    s.edit.ghost = None;
                                    if d.phase == rune::Phase::Down {
                                        s.edit.drag = None;
                                        s.edit.trim_drag = None;
                                        s.edit.fade_drag = if editable {
                                            super::edit::ClipFade::begin(s, clip_id, i, edge)
                                        } else {
                                            None
                                        };
                                        return;
                                    }
                                    let Some(mut fade) = s.edit.fade_drag.take() else {
                                        return;
                                    };
                                    if d.cancelled() || !fade.valid(s, clip_id) {
                                        return;
                                    }
                                    if d.dx.abs() <= 4. {
                                        if d.phase != rune::Phase::Up {
                                            s.edit.fade_drag = Some(fade);
                                        }
                                        return;
                                    }
                                    let ticks = (d.dx / ppt).round() as i64;
                                    let delta = match edge {
                                        super::edit::FadeEdge::In => ticks,
                                        super::edit::FadeEdge::Out => -ticks,
                                    };
                                    fade.slide(delta);
                                    if d.phase == rune::Phase::Up {
                                        fade.commit(s);
                                        tx.focus("arrangement", false);
                                    } else {
                                        s.edit.fade_drag = Some(fade);
                                    }
                                }),
                        );
                    }
                }
                body = body.child(item);
            }
            // Adjacent-overlap transitions: every isolated partial overlap on
            // the lane marks its span once, above the clips. A plain dim zone
            // is an unpaired overlap — the crossfade candidate — and the
            // accent X is an active equal-power pair. The zone is passive:
            // hit-testing stays with the clips beneath it, and the context
            // menu carries the pair state and length textually.
            for ov in rizzdaw_rune::controller::overlaps(t.clips()) {
                let zl = ((ov.start as f32 - left) * ppt).clamp(0., width);
                let zr = ((ov.end as f32 - left) * ppt).clamp(0., width);
                if zr - zl < 1. {
                    continue;
                }
                let zw = zr - zl;
                let ch = rh - 6. * u;
                let right = t.clips()[ov.left + 1].id();
                let mut zone = Shape::new().rect(
                    [0., 0., zw, ch],
                    if ov.paired {
                        self.accent.alpha(0.10)
                    } else {
                        self.ink.alpha(0.06)
                    },
                );
                if ov.paired {
                    let slope = self.accent.alpha(0.85);
                    zone = zone.stroke([[0., 0.], [zw, ch]], 1.4 * u, slope).stroke(
                        [[zw, 0.], [0., ch]],
                        1.4 * u,
                        slope,
                    );
                }
                body = body.child(
                    canvas(zone.view_box(zw, ch))
                        .key(if ov.paired {
                            format!("clip-xfade-{right}")
                        } else {
                            format!("clip-overlap-{right}")
                        })
                        .size(zw, ch)
                        .absolute(x + zl, y + 3. * u)
                        .a11y_hidden(),
                );
            }
            if let Some(progress) = take.filter(|take| take.track == track_id) {
                let start = (progress.start as f32 - left) * ppt;
                let end = start + progress.ticks as f32 * ppt;
                let a = start.max(0.);
                let b = end.min(width);
                if b > a && header_h > 8. * u {
                    let height = header_h - 6. * u;
                    let color = if progress.recording {
                        self.record_ink()
                    } else {
                        self.accent
                    };
                    let mut shape = Shape::new().rect([0., 0., b - a, height], color.alpha(0.24));
                    s.performance_take
                        .for_each_gate(progress.ticks, |key, on, off| {
                            let l = (start + on as f32 * ppt).max(a);
                            let r = (start + off as f32 * ppt).max(l + u).min(b);
                            if r > l {
                                let row = (84. - key as f32).clamp(0., 48.) / 48.;
                                shape = std::mem::take(&mut shape)
                                    .rect([l - a, row * (height - 3. * u), r - l, 3. * u], color);
                            }
                        });
                    body = body.child(
                        canvas(shape.view_box(b - a, height))
                            .key("arrange-midi-footprint")
                            .size(b - a, height)
                            .absolute(x + a, y + 3. * u)
                            .border(1., color)
                            .a11y_hidden(),
                    );
                }
            }
            body = strips.draw(body, gutter, t, y);
        }
        for (n, &[gx, gy, gw, gh]) in s.edit.ghost.iter().flatten().enumerate() {
            body = body.child(
                el().key(if n == 0 {
                    "clip-ghost".to_owned()
                } else {
                    format!("clip-ghost-{n}")
                })
                .absolute(gx, gy)
                .size(gw, gh)
                .radius(3. * u)
                .fill(self.accent.alpha(0.32))
                .border(1.5, self.accent),
            );
        }
        if let Some(target) = s.edit.file_drop {
            let track_count = tracks.len();
            // `None` is the import controller's new-track sentinel; visually that
            // is the first lane after the existing arrangement.
            let insertion_lane = target.lane.unwrap_or(track_count).min(track_count);
            let mut lane_y = None;
            if insertion_lane >= first {
                let y = ruler + (insertion_lane - first) as f32 * rh;
                let bottom = (y + rh - 1.).min(h);
                if y < h && bottom > y + 2. {
                    lane_y = Some(y);
                    body = body
                        .child(
                            el().key("file-drop-lane")
                                .absolute(0., y)
                                .size(w, bottom - y)
                                .fill(self.accent.alpha(0.065))
                                .frame_motion(Anim::INSTANT)
                                .transition(rune::Transition::none())
                                .a11y_hidden(),
                        )
                        .child(
                            el().key("file-drop-lane-edge")
                                .absolute(x, y)
                                .size(width, 1.5 * u)
                                .fill(self.accent.alpha(0.55))
                                .frame_motion(Anim::INSTANT)
                                .transition(rune::Transition::none())
                                .a11y_hidden(),
                        )
                        .child(
                            el().key("file-drop-lane-edge-bottom")
                                .absolute(x, bottom - 1.5 * u)
                                .size(width, 1.5 * u)
                                .fill(self.accent.alpha(0.35))
                                .frame_motion(Anim::INSTANT)
                                .transition(rune::Transition::none())
                                .a11y_hidden(),
                        );
                }
            }
            let forge = target.kind == super::edit::FileDropKind::ForgePreset;
            let px = x + ((target.tick as f32 - left) * ppt).clamp(0., width);
            if !forge {
                body = body.child(
                    el().key("file-drop-position")
                        .absolute(px - 1. * u, 0.)
                        .size(2. * u, h)
                        .fill(self.accent.alpha(0.88))
                        .frame_motion(Anim::INSTANT)
                        .transition(rune::Transition::none())
                        .a11y_hidden(),
                );
            }
            let bar = 1. + target.tick as f32 / BAR;
            let caption = if forge {
                "Apply Forge preset".into()
            } else if target.lane.is_some() {
                format!("Bar {bar:.2}")
            } else {
                format!("New track  ·  Bar {bar:.2}")
            };
            let caption_w = if forge {
                116.
            } else if target.lane.is_some() {
                66.
            } else {
                142.
            } * u;
            let flag_x = if forge {
                (x + width * 0.5 - caption_w * 0.5).clamp(x, (x + width - caption_w).max(x))
            } else {
                (px + 5. * u).clamp(x, (x + width - caption_w).max(x))
            };
            let flag_y = lane_y.map_or(6. * u, |y| (y + 4. * u).min((h - 22. * u).max(6. * u)));
            body = body.child(
                el().key("file-drop-flag")
                    .absolute(flag_x, flag_y)
                    .size(caption_w, 18. * u)
                    .radius(4. * u)
                    .fill(self.accent)
                    .center()
                    .frame_motion(Anim::INSTANT)
                    .transition(rune::Transition::none())
                    .a11y_hidden()
                    .child(
                        self.label(caption, 9.5, 720., self.bg)
                            .transition(rune::Transition::none()),
                    ),
            );
        }
        // U09: honest payload + target card for live in-app browser drags.
        // Absent whenever no real payload drag is over the arrangement; never
        // shown for OS file drops (Rune provides no hover state for them).
        #[cfg(feature = "workspace-experimental")]
        if let Some(model) = s
            .edit
            .file_drop_overlay
            .as_ref()
            .filter(|model| model.active)
        {
            let card_max = (width - 8. * u).max(128.);
            let panel = crate::workspace_ui::drop_overlay::target_card_sized(
                &s.edit.file_drop_ui,
                self.tokens,
                model,
                card_max,
            );
            let card = crate::workspace_ui::drop_overlay::CARD_WIDTH.min(card_max);
            let card_h = (if model.payload_label.is_some() {
                20. * u
            } else {
                0.
            }) + model.targets.len() as f32
                * crate::workspace_ui::drop_overlay::ROW_HEIGHT
                + 16. * u;
            let px = (x + width - card - 4. * u).max(x + 4. * u);
            let py = (ruler + 6. * u).min((h - card_h - 4. * u).max(4. * u));
            body = body.child(panel.absolute(px, py));
        }
        s.viewport.set((left, ppt, width));
        s.cursor_position();
        body.child(
            el().absolute(x, 0.).size(width, h).clip_soft(0.).child(
                el().key("cursor")
                    .absolute(0., 0.)
                    .size(1.5 * u, h)
                    .fill(if self.theme.is_some() {
                        self.tokens.warning
                    } else {
                        self.ink
                    })
                    .live_offset(&s.cursor),
            ),
        )
        .child(ctxmenu::overlay(
            s,
            self,
            ctxmenu::Surface::Arrange,
            "arrangement",
            (w, h),
            arrangement_entries,
            arrangement_execute,
        ))
    }

    pub fn detail(&self, s: &Studio, w: f32, h: f32) -> El {
        self.preview().render_detail(s, w, h)
    }

    fn render_detail(&self, s: &Studio, w: f32, h: f32) -> El {
        let u = self.scale;
        let mut panel = el()
            .key("inspector")
            .size(w, h)
            .fill(self.panel)
            .clip_soft(0.);
        let Some(t) = s.song.doc().tracks().get(s.track) else {
            return panel;
        };
        let Some(c) = t.clips().get(s.clip) else {
            if s.page == crate::Page::Arrange
                && s.song
                    .doc()
                    .tracks()
                    .iter()
                    .all(|track| track.clips().is_empty())
            {
                return self.first_sound(s, panel, w, h);
            }
            return panel.child(
                self.label(format!("{}   /   No clips", t.name()), 16., 600., self.ink)
                    .absolute(20., 20.),
            );
        };
        // The contextual Editor falls through to detail when the strict
        // MIDI decoder refuses a recipe. Keep its stored notes visible.
        if let Some(stored) = crate::Controller::midi_overview(c)
            && let Err(reason) = crate::Controller::editable_midi_grid(t, c)
        {
            return crate::notes::overview::view(self, w, h, stored, &reason.to_string());
        }
        let color = tint(t);
        let info = if s.song.events(c).is_empty() {
            "SOURCE".to_owned()
        } else {
            format!("{} EVENTS", s.song.events(c).len())
        };
        let notes = s.song.events(c);
        let mut pitches: Vec<_> = notes.iter().map(|n| n.key).collect();
        pitches.sort_unstable();
        pitches.dedup();
        let x = 267. * u;
        let compact = h < 190. * u;
        let show_fades = h >= 154. * u;
        panel = panel.child(el().size(3. * u, h).fill(color).absolute(0., 0.));
        let name_y = if compact { 9. } else { 20. } * u;
        let clip = c.id();
        let revision = s.song.ctl.document_revision();
        let name = if let Some(entry) = s.edit.rename_entry.as_ref().filter(|e| e.clip == clip) {
            rune::text_input(&entry.edit, TextStyle::new(13., 700.).lh(16.))
                .key("inspector-name-entry")
                .label("Clip name")
                .single_line()
                .size(130. * u, 24. * u)
                .padding(3. * u)
                .color(self.ink)
                .fill(self.bg)
                .radius(3.)
                .border(
                    1.,
                    if entry.rejected.as_ref() == Some(&entry.edit.text) {
                        self.tokens.danger
                    } else {
                        self.accent
                    },
                )
                .focus_ring(2., 1., self.ink)
                .help("Enter saves the name · Escape cancels")
                .on_edit_opt(move |s: &mut Studio| {
                    let entry = s.edit.rename_entry.as_mut().filter(|e| e.clip == clip)?;
                    Some(&mut entry.edit)
                })
                .on_submit(submit_clip_name)
                .on_focus_change(move |s: &mut Studio, focused, _| {
                    if !focused && s.edit.rename_entry.as_ref().is_some_and(|e| e.clip == clip) {
                        s.edit.rename_entry = None;
                    }
                })
                .on_key_preview(|s: &mut Studio, event, tx: &mut rune::Tx| {
                    if event.key != rune::Key::Escape {
                        return false;
                    }
                    s.edit.rename_entry = None;
                    tx.focus("arrangement", true);
                    true
                })
                .absolute(14. * u, name_y - 2. * u)
        } else {
            el().key("inspector-name")
                .size(134. * u, 22. * u)
                .clip_soft(0.)
                .label(format!("Rename clip {}", c.name()))
                .child(self.label(short(c.name(), 15), 16., 700., self.ink))
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                    let Some(current) = s
                        .song
                        .doc()
                        .tracks()
                        .get(s.track)
                        .and_then(|t| t.clips().get(s.clip))
                    else {
                        return;
                    };
                    if current.id() != clip || s.song.ctl.document_revision() != revision {
                        return;
                    }
                    let mut edit = rune::TextEdit::new(current.name().to_owned());
                    edit.anchor = 0;
                    edit.focus = edit.text.len();
                    s.edit.rename_entry = Some(super::edit::RenameEntry {
                        clip,
                        snapshot: s.song.doc().clone(),
                        revision,
                        edit,
                        rejected: None,
                    });
                    tx.focus("inspector-name-entry", false);
                    tx.select_all_text("inspector-name-entry".to_owned());
                })
                .absolute(14. * u, name_y)
        };
        panel = panel
            .child(name)
            .child(
                self.label(&info, 10., 650., self.accent)
                    .absolute(151. * u, if compact { 14. } else { 25. } * u),
            )
            .child(
                self.label(
                    format!(
                        "Bar {:.2}    /    {:.2} bars",
                        1. + c.start().get() as f32 / BAR,
                        c.length().get() as f32 / BAR
                    ),
                    12.,
                    500.,
                    self.dim,
                )
                .absolute(14. * u, if compact { 34. } else { 48. } * u),
            );
        if s.song.events(c).is_empty() {
            // Sample-accurate metadata for audio clips, bottom-anchored in the
            // inspector's text column: a footer below the gain rows that reads
            // in explicitly labeled source units, distinct from the musical
            // bars above. It yields when the panel is too short for it to sit
            // clear of the rows.
            let rows_bottom = if show_fades && compact {
                152.
            } else if show_fades {
                173.
            } else if compact {
                118.
            } else {
                139.
            } * u;
            let footer_y = h - 15. * u;
            if footer_y >= rows_bottom + 4. * u {
                let rate = s.song.doc().media()[&c.media()].native_rate();
                let frames = length_frames(c.length().get(), s.song.doc().tempo().get(), rate);
                let khz = rate as f64 / 1000.;
                let rate_text = if khz.fract().abs() < 1e-9 {
                    format!("{} kHz", khz as u32)
                } else {
                    format!("{khz:.1} kHz")
                };
                panel = panel.child(
                    self.label(
                        format!(
                            "Length {} samples \u{00b7} offset {} \u{00b7} {}",
                            frames,
                            c.source_offset().get(),
                            rate_text
                        ),
                        9.5,
                        500.,
                        self.dim,
                    )
                    .max_w((x - 22. * u).max(60.))
                    .truncate()
                    .absolute(14. * u, footer_y),
                );
            }
        }
        let id = c.id();
        let track = t.id();
        for (row, (key, scope, db, floor)) in [
            ("gain", "Clip gain", c.gain_db().get(), -120.),
            (
                "volume",
                "Track volume",
                t.volume_db().get(),
                rizz_engine::VOLUME_FLOOR_DB,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = ((if compact { 56. } else { 77. }) + row as f32 * 34.) * u;
            let value = if db.is_finite() {
                format!("{db:+.1} dB")
            } else {
                "−∞ dB".into()
            };
            panel = panel.child(
                self.label(scope, 11.5, 550., self.dim)
                    .absolute(14. * u, y + 6. * u),
            );
            if row == 0 {
                let ceiling = rizz_core::document::MAX_CLIP_GAIN_DB;
                let readout = rune::LiveText::new(value.as_str());
                let original = value.clone();
                let owner = s.song.doc().clone();
                // A replacement inspector must not inherit a captured pointer.
                let drag_key = format!("gain-drag-{id:?}-{revision}-{:p}", &*owner);
                let fraction = (db.max(floor) - floor) / (ceiling - floor);
                panel = panel.child(
                    el().key(drag_key)
                        .size(72. * u, 28. * u)
                        .fill(self.grid)
                        .hover_fill(self.control_hover())
                        .help("Drag left or right for clip gain. Hold Shift for fine control.")
                        .child(
                            self.label(&value, 12., 650., self.ink)
                                .live_text(&readout)
                                .w(70. * u)
                                .absolute(2. * u, 4. * u),
                        )
                        .child(
                            el().size(72. * u * fraction, 3. * u)
                                .fill(self.accent)
                                .absolute(0., 25. * u),
                        )
                        .pointer_buttons([rune::PointerButton::Primary])
                        .on_drag(move |s: &mut Studio, d, tx| {
                            let valid = s.song.ctl.document_revision() == revision
                                && std::sync::Arc::ptr_eq(&owner, s.song.doc())
                                && s.song.doc().tracks().get(s.track).is_some_and(|t| {
                                    t.id() == track
                                        && t.clips().get(s.clip).is_some_and(|c| c.id() == id)
                                });
                            if d.phase == rune::Phase::Down {
                                d.data = 1.;
                            }
                            if !valid || d.cancelled() || d.data != 1. {
                                d.data = 0.;
                                readout.set(original.clone());
                                return;
                            }
                            let stride = if d.press_mods().shift { 8. } else { 1. };
                            let ticks = (d.dx / (u * stride)).round();
                            let raw = db.max(floor) + ticks / 10.;
                            let next = if ticks == 0. {
                                db
                            } else if raw < floor {
                                f32::NEG_INFINITY
                            } else {
                                raw.min(ceiling)
                            };
                            if d.phase == rune::Phase::Up {
                                readout.set(original.clone());
                                if next != db {
                                    s.run(|ctl| ctl.set_clip_gain(id, next));
                                }
                            } else {
                                readout.set(if next.is_finite() {
                                    format!("{next:+.1} dB")
                                } else {
                                    "−∞ dB".to_owned()
                                });
                                tx.live_only();
                            }
                        })
                        .absolute(85. * u, y),
                );
            } else {
                panel = panel.child(
                    self.label(&value, 12., 650., self.ink)
                        .absolute(95. * u, y + 6. * u),
                );
            }
            let step = move |s: &mut Studio, delta: f32| {
                let next = if db < floor && delta > 0. {
                    floor
                } else if db + delta < floor {
                    f32::NEG_INFINITY
                } else {
                    db + delta
                };
                s.run(|ctl| {
                    if row == 0 {
                        ctl.set_clip_gain(id, next)
                    } else {
                        ctl.set_volume(track, next)
                    }
                });
            };
            // One keyboard stop per row, following the tempo transport
            // pattern: the row is a focusable slider-role control handling
            // arrow adjustment itself, and the −/+ faces are presentation
            // affordances that click through but never take focus.
            let mut rowctl = el()
                .key(key)
                .role("slider")
                .label(format!("{scope} {value}"))
                .focusable(true)
                .focus_ring(2., 1., self.accent)
                .size(60. * u, 28. * u)
                .a11y_value(&value)
                .range_value(f64::from(db), f64::from(floor), 24.)
                .on_key_preview(move |s: &mut Studio, ev, _| {
                    if ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.logo {
                        return false;
                    }
                    let delta = match ev.key {
                        rune::Key::Left | rune::Key::Down => -1.,
                        rune::Key::Right | rune::Key::Up => 1.,
                        _ => return false,
                    };
                    step(s, if ev.mods.shift { delta * 0.1 } else { delta });
                    true
                });
            for (i, (label, delta)) in [("−", -1.), ("+", 1.)].into_iter().enumerate() {
                rowctl = rowctl.child(
                    self.control(&format!("{key}-{i}"), label, 28., false, move |s| {
                        step(s, delta)
                    })
                    .label(format!(
                        "{scope} {value}, {} by 1 dB",
                        if i == 0 { "decrease" } else { "increase" }
                    ))
                    .role("presentation")
                    .focusable(false)
                    .absolute(32. * i as f32 * u, 0.),
                );
            }
            panel = panel.child(rowctl.absolute(161. * u, y));
        }
        if show_fades {
            panel = panel.child(
                fade::row(self, s, c).absolute(14. * u, if compact { 124. } else { 145. } * u),
            );
        }
        let area = w - x - 16. * u;
        let height = h - 30. * u;
        let mut grid = Shape::new().rect([0., 0., area, height], self.bg);
        let beats = c.length().get() as f32 / (BAR / 4.);
        let ruler =
            crate::notes::ruler::Ruler::new((beats / 4.).ceil() as u64, area / beats, u, false);
        // Cover the entire clip. Thin very long audio clips instead of
        // drawing only their first 128 beats.
        let count = beats.ceil() as usize;
        let step = count.div_ceil(512).max(1).next_power_of_two();
        for beat in (0..count).step_by(step) {
            let left = beat as f32 * area / beats;
            grid = grid.rect([left, 0., 1., height], self.grid);
            if ruler.fits(beat as u64, area - left) {
                panel = panel.child(
                    self.label(format!("{}.1", beat / 4 + 1), 10., 650., self.dim)
                        .key(format!("detail-ruler-{beat}"))
                        .size(ruler.width, 16. * u)
                        .truncate()
                        .absolute(x + left + ruler.inset, 5. * u),
                );
            }
        }
        if let (Some(low), Some(high)) = (pitches.first(), pitches.last()) {
            let span = (high - low).max(1) as f32;
            let mut prev = -20. * u;
            for key in pitches.iter().rev() {
                let y =
                    height * (0.07 + 0.74 * (high - key) as f32 / span) + (height * 0.035).min(6.);
                grid = grid.rect([0., y, area, 1.], self.grid.alpha(0.55));
                if y - prev >= 13. * u {
                    let name = if *high < 16 {
                        format!("P{:02}", key + 1)
                    } else {
                        let pc = [
                            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                        ][usize::from(*key) % 12];
                        format!("{pc}{}", i16::from(*key) / 12 - 1)
                    };
                    panel = panel.child(
                        self.label(name, 10., 650., self.dim)
                            .absolute(x - 32. * u, y + 17. * u),
                    );
                    prev = y;
                }
            }
            grid = grid.rect(
                [0., height * 0.88, area, height * 0.12],
                self.grid.alpha(0.24),
            );
            panel = panel.child(
                self.label("VEL", 9., 700., self.dim)
                    .absolute(x - 32. * u, 18. * u + height * 0.94),
            );
        } else {
            grid = grid.rect([0., height * 0.5, area, 1.], self.grid);
        }
        let shape = marks(
            &s.song,
            c,
            grid,
            Plot {
                note_alpha_floor: self.note_alpha_floor(),
                width: area,
                height,
                ppt: area / c.length().get() as f32,
                offset: 0.,
                device_scale: self.device_scale,
                fg: self.signal(!notes.is_empty(), color),
            },
            true,
        );
        panel.child(
            canvas(shape.view_box(area, height))
                .label(format!("{}: {} over {:.2} beats", c.name(), info, beats))
                .size(area, height)
                .absolute(x, 23. * u),
        )
    }
}

#[cfg(feature = "workspace-experimental")]
const FILE_DROP_OVERLAY_KEY: &str = "arrange";

/// Real in-app payload identity for the arrangement target overlay (U09).
#[cfg(feature = "workspace-experimental")]
struct DropPayloadInfo {
    label: String,
    forge: bool,
    audio_supported: bool,
}

/// Describe only typed browser payloads that Studio actually accepts.
/// Operating-system drops arrive through Rune's `.on_drop_files` at release
/// with no hover point, so they are never represented by this in-app overlay.
#[cfg(feature = "workspace-experimental")]
fn drop_payload_info(hover: &rune::PayloadHover) -> Option<DropPayloadInfo> {
    if let Some(pad) = hover.downcast_ref::<super::sampler::PadDrag>() {
        return Some(DropPayloadInfo {
            label: format!("Print pad {}", pad.pad + 1),
            forge: false,
            audio_supported: true,
        });
    }
    use super::browser::{BrowserFileDrag, BrowserForgeDrag};
    if let Some(drag) = hover.downcast_ref::<BrowserFileDrag>() {
        let name = drag
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| drag.path.display().to_string());
        let supported = drag.project.is_some()
            || drag
                .path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(rizzdaw_rune::controller::browser_index::is_audio_extension);
        return Some(DropPayloadInfo {
            label: format!("Audio file · {name}"),
            forge: false,
            audio_supported: supported,
        });
    }
    hover
        .downcast_ref::<BrowserForgeDrag>()
        .map(|drag| DropPayloadInfo {
            label: format!("Forge preset · {}", drag.preset),
            forge: true,
            audio_supported: true,
        })
}

#[cfg(feature = "workspace-experimental")]
fn file_drop_row(
    s: &Studio,
    payload: &DropPayloadInfo,
    target: super::edit::FileDropTarget,
) -> crate::workspace_ui::drop_overlay::DropTarget {
    use crate::workspace_ui::drop_overlay::DropTarget;
    if !payload.audio_supported {
        return DropTarget {
            key: "unsupported".to_string(),
            label: "File type cannot be imported — use WAV, FLAC or MP3 audio".to_string(),
            accepts: false,
        };
    }
    let forge = target.kind == super::edit::FileDropKind::ForgePreset;
    let bar = 1. + target.tick as f32 / BAR;
    let track_name = |lane: usize| {
        s.song
            .doc()
            .tracks()
            .get(lane)
            .map(|track| track.name().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Track".to_string())
    };
    match (target.lane, forge) {
        (Some(lane), false) => DropTarget {
            key: format!("lane-{lane}"),
            label: format!(
                "Track {:02} · {} — bar {:.2}",
                lane + 1,
                track_name(lane),
                bar
            ),
            accepts: true,
        },
        (Some(lane), true) => DropTarget {
            key: format!("lane-{lane}"),
            label: format!(
                "Track {:02} · {} — apply Forge preset",
                lane + 1,
                track_name(lane)
            ),
            accepts: true,
        },
        (None, false) => DropTarget {
            key: "new-track".to_string(),
            label: format!("New track — bar {:.2}", bar),
            accepts: true,
        },
        (None, true) => DropTarget {
            key: "no-lane".to_string(),
            label: "No track lane — drop a Forge preset on an existing track".to_string(),
            accepts: false,
        },
    }
}

#[cfg(feature = "workspace-experimental")]
fn sync_file_drop_overlay(
    s: &mut Studio,
    payload: &DropPayloadInfo,
    mut target: super::edit::FileDropTarget,
) {
    use crate::workspace_ui::drop_overlay::DropOverlayModel;
    if payload.forge {
        target.kind = super::edit::FileDropKind::ForgePreset;
    }
    let row = file_drop_row(s, payload, target);
    let revision = {
        match &s.edit.file_drop_overlay {
            Some(previous)
                if previous.active
                    && previous.payload_label.as_deref() == Some(payload.label.as_str())
                    && previous.targets.len() == 1
                    && previous.targets[0] == row =>
            {
                previous.revision
            }
            Some(previous) => previous.revision.saturating_add(1).max(1),
            None => 1,
        }
    };
    s.edit.file_drop_overlay = Some(DropOverlayModel {
        key: FILE_DROP_OVERLAY_KEY.to_string(),
        active: true,
        payload_label: Some(payload.label.clone()),
        targets: vec![row],
        revision,
    });
    s.edit.file_drop_ui.pointer = Some((0.0, 0.0));
}

#[cfg(feature = "workspace-experimental")]
fn clear_file_drop_overlay(s: &mut Studio) {
    s.edit.file_drop_overlay = None;
    s.edit.file_drop_ui.pointer = None;
}

/// Viewport geometry needed to turn an arrangement-local browser-file drag
/// position into the same insertion target used by the drop handler.
#[derive(Clone, Copy, Debug)]
struct ArrangementDropMetrics {
    sidebar: f32,
    width: f32,
    ruler: f32,
    row_height: f32,
    first: usize,
    count: usize,
    left: f32,
    ppt: f32,
}

/// Single source of truth for browser-file drop targeting. Dropping over the
/// ruler targets the selected lane; dropping in the unused rows below the last
/// lane returns `lane: None`, which the import controller treats as "append a
/// new track". Keeping this pure lets hover feedback and the eventual drop never
/// disagree about where the clip will land.
fn browser_file_drop_target(
    track_count: usize,
    selected: usize,
    x: f32,
    y: f32,
    metrics: ArrangementDropMetrics,
) -> super::edit::FileDropTarget {
    let lane = if track_count == 0 {
        None
    } else if y < metrics.ruler {
        Some(selected.min(track_count - 1))
    } else {
        let row =
            metrics.first + ((y - metrics.ruler).max(0.) / metrics.row_height).floor() as usize;
        (row < metrics.first + metrics.count && row < track_count).then_some(row)
    };
    let tick = (metrics.left + (x - metrics.sidebar).clamp(0., metrics.width) / metrics.ppt)
        .round()
        .max(0.) as i64;
    super::edit::FileDropTarget {
        lane,
        tick,
        kind: super::edit::FileDropKind::Audio,
    }
}

fn pad_tick(s: &Studio, tick: i64) -> i64 {
    let step = s.drag_step().max(1);
    (tick.saturating_add(step / 2) / step).saturating_mul(step)
}

fn lift(color: Color, min: f32) -> Color {
    let l = color.luminance();
    if l < min {
        color.mix(Color::srgb(0xffffff), (min - l) / (1. - l))
    } else {
        color
    }
}

#[derive(Clone, Copy)]
struct Plot {
    note_alpha_floor: f32,
    device_scale: f32,
    width: f32,
    height: f32,
    ppt: f32,
    offset: f32,
    fg: Color,
}

// A single retained Rune canvas per visible clip, never a UI node per note or sample.
fn marks(song: &Score, c: &Clip, mut shape: Shape, plot: Plot, detail: bool) -> Shape {
    let Plot {
        note_alpha_floor,
        device_scale,
        width,
        height,
        ppt,
        offset,
        fg,
    } = plot;
    let notes = song.events(c);
    if !notes.is_empty() {
        let lo = notes.iter().map(|n| n.key).min().unwrap_or(0);
        let hi = notes.iter().map(|n| n.key).max().unwrap_or(0);
        let span = (hi - lo).max(1) as f32;
        for n in notes {
            let start = n.start * ppt + offset;
            let left = start.max(0.);
            let end = (start + (n.len * ppt).max(1.8)).min(width);
            if end <= left {
                continue;
            }
            let y = height * (0.07 + 0.74 * (hi - n.key) as f32 / span);
            let h = if detail {
                (height * 0.07).min(12.)
            } else {
                (height * 0.12).clamp(1.8, 5.)
            };
            shape = shape.rounded_rect(
                [left, y, end - left, h],
                1.,
                fg.alpha(note_alpha_floor + (1. - note_alpha_floor) * n.velocity as f32 / 128.),
            );
            if detail {
                let vel = height * 0.11 * n.velocity as f32 / 127.;
                shape = shape.rect([left, height - vel, 2., vel], fg);
            }
        }
    } else if let Some(pyramid) = song.peaks.get(&c.media()) {
        use rizzdaw_rune::timeline::{ClipSpan, Viewport, VisibleClip, Waveform, frames_per_tick};
        let view = Viewport {
            left_tick: -f64::from(offset) / f64::from(ppt),
            px_per_tick: ppt.into(),
            width: width.into(),
            height: height.into(),
            scroll_y: 0.,
            track_height: height.into(),
        };
        let visible = VisibleClip {
            span: ClipSpan {
                start: 0,
                end: c.length().get(),
                track: 0,
                clip: 0,
            },
            x0: 0.,
            x1: view.width,
            y0: 0.,
            y1: view.height,
        };
        let wave = Waveform {
            source_offset: c.source_offset().get() as u64,
            frames: pyramid.frames(),
            frames_per_tick: frames_per_tick(
                song.doc().tempo().get(),
                song.doc().media()[&c.media()].native_rate(),
            ),
        };
        let spp = wave.frames_per_pixel(&view, device_scale.into());
        let Some(level) = pyramid.level(pyramid.level_for_samples_per_pixel(spp)) else {
            return shape;
        };
        let raw = if spp < level.samples_per_pair() as f64 {
            song.ctl.native_audio(c.media())
        } else {
            None
        };
        let stride = if raw.is_some() {
            1
        } else {
            level.samples_per_pair()
        };
        let channels = pyramid.channels() as usize;
        let lanes = if detail && channels == 2 && height >= 80. {
            2
        } else {
            1
        };
        let half = height / (2. * lanes as f32);
        let pixel = 1. / device_scale;
        for lane in 0..lanes {
            let mid = (lane * 2 + 1) as f32 * half;
            shape = shape.rect([0., mid, width, pixel], fg.alpha(0.18));
            wave.columns(
                &view,
                visible,
                device_scale.into(),
                stride,
                |i| {
                    (lane..channels)
                        .step_by(lanes)
                        .filter_map(|ch| match &raw {
                            Some(pcm) => pcm.channel(ch).get(i).map(|&v| (v, v)),
                            None => level.min_max(ch, i),
                        })
                        .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
                },
                |i, lo, hi| {
                    if lo == 0. && hi == 0. {
                        return;
                    }
                    let top = mid - hi.clamp(-1., 1.) * half;
                    let bottom = mid - lo.clamp(-1., 1.) * half;
                    shape = std::mem::take(&mut shape).rect(
                        [i as f32 * pixel, top, pixel, (bottom - top).max(pixel)],
                        fg,
                    );
                },
            );
        }
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Key, KeyEvent, Runtime};
    use std::path::{Path, PathBuf};

    fn metrics() -> ArrangementDropMetrics {
        ArrangementDropMetrics {
            sidebar: 192.,
            width: 800.,
            ruler: 30.,
            row_height: 50.,
            first: 2,
            count: 4,
            left: 960.,
            ppt: 2.,
        }
    }

    #[test]
    fn browser_file_drop_target_matches_lanes_ruler_blank_space_and_time_clamps() {
        let m = metrics();
        let ruler = browser_file_drop_target(8, 5, 192., 10., m);
        assert_eq!(
            ruler.lane,
            Some(5),
            "the ruler drops onto the selected lane"
        );
        assert_eq!(ruler.tick, 960);

        let lane = browser_file_drop_target(8, 5, 292., 80., m);
        assert_eq!(lane.lane, Some(3));
        assert_eq!(lane.tick, 1010);

        // Row six is just outside the four-row visible window (rows 2..6).
        let below = browser_file_drop_target(8, 5, 292., 230., m);
        assert_eq!(
            below.lane, None,
            "unused arrangement space appends a new track"
        );

        // Row five exists geometrically but not in a five-track document.
        let missing = browser_file_drop_target(5, 5, 292., 180., m);
        assert_eq!(missing.lane, None);

        // Horizontal drops clamp to the timeline edges, including drops over the
        // track-header sidebar (which are still valid arrangement drops).
        let before = browser_file_drop_target(8, 5, 0., 80., m);
        assert_eq!(before.tick, 960);
        let after = browser_file_drop_target(8, 5, 1200., 80., m);
        assert_eq!(after.tick, 1360);
    }

    #[test]
    fn inspector_fade_entry_preserves_both_ends_and_rejects_stale_undo() -> anyhow::Result<()> {
        let mut rt = inspector_runtime()?;
        rt.frame(0.);
        let press = |rt: &mut Runtime<Studio>, key| {
            let event = rune::KeyEvent::from(key);
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };
        let ends = |s: &Studio| {
            let c = &s.song.doc().tracks()[s.track].clips()[s.clip];
            (c.fade_in().get(), c.fade_out().get(), c.fade_shape())
        };
        let initial = rt.state.song.doc().clone();
        let track = &initial.tracks()[rt.state.track];
        let original = ends(&rt.state);
        assert_eq!((original.0, original.1), (0, 0));
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("inspector-fade-out");
        rt.frame(0.016);
        rt.paste("101");
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref() == Some("194 ticks · 101.04 ms"))
        );
        assert!(std::sync::Arc::ptr_eq(&initial, rt.state.song.doc()));
        press(&mut rt, rune::Key::Enter);
        assert_eq!(ends(&rt.state), (0, 194, original.2));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let out = rt.state.song.doc().clone();
        rt.click("inspector-fade-in");
        rt.frame(0.016);
        for (input, reason) in [
            ("-1", "milliseconds"),
            ("4001", "Longer"),
            ("3900", "Overlaps"),
        ] {
            press(&mut rt, rune::Key::Command('a'));
            rt.paste(input);
            rt.frame(0.016);
            press(&mut rt, rune::Key::Enter);
            assert!(rt.state.notice.contains(reason), "{}", rt.state.notice);
            let entry = rt.state.edit.fade_entry.as_ref().unwrap();
            assert_eq!(entry.rejected.as_deref(), Some(input));
            assert_eq!(entry.edit.text, input);
            assert!(std::sync::Arc::ptr_eq(&out, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        }
        press(&mut rt, rune::Key::Escape);
        assert!(rt.state.edit.fade_entry.is_none());
        rt.click("inspector-fade-in");
        rt.frame(0.016);
        rt.paste("3899");
        press(&mut rt, rune::Key::Enter);
        assert_eq!(ends(&rt.state), (7486, 194, original.2));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
        rt.frame(0.016);
        assert!(std::sync::Arc::ptr_eq(&out, rt.state.song.doc()));
        rt.click("inspector-fade-in");
        rt.frame(0.016);
        rt.paste("100");
        rt.update(|s, _| {
            s.song.ctl.rename_track(track.id(), "Temporary").unwrap();
            assert!(s.song.ctl.undo().unwrap());
        });
        rt.frame(0.016);
        press(&mut rt, rune::Key::Enter);
        assert!(rt.state.notice.contains("changed"), "{}", rt.state.notice);
        assert!(rt.state.edit.fade_entry.is_none());
        assert!(std::sync::Arc::ptr_eq(&out, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn inspector_fade_float_owns_focus_across_mixer_blur_and_close() -> anyhow::Result<()> {
        use crate::float::{Panel, float};
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut studio = Studio::new(Score::load(&path, true)?);
        studio.switch(crate::Page::Mixer);
        let size = (1280., 720.);
        let mut rt = rune::AppSpec::without_init("Studio", size, crate::view)
            .with_state(studio)
            .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        let editor = Panel::Editor.key();
        rt.update(|s, tx| {
            tx.focus("play", true);
            float(s, Panel::Editor, tx);
        });
        rt.frame(0.016);
        let open = |w: &mut Runtime<Studio>, text: &str| {
            w.window_focus(true);
            w.frame(0.016);
            w.click("inspector-fade-out");
            w.frame(0.016);
            w.update(|_, tx| assert!(tx.focus_within("inspector-fade-out-entry")));
            w.paste(text);
            w.frame(0.016);
        };
        rt.with_window(editor, |w| open(w, "200")).unwrap();
        // Main-window deactivation may be delivered after the float opened.
        rt.frame(0.016);
        assert!(rt.state.edit.fade_entry.is_some());
        rt.with_window(editor, |w| {
            context_key(w, Key::Enter);
            assert!(w.state.edit.fade_entry.is_none());
            w.update(|_, tx| assert!(tx.focus_within("inspector-fade-out")));
        })
        .unwrap();
        assert!(rt.state.page == crate::Page::Mixer);
        let committed = rt.state.song.doc().clone();
        assert_eq!(
            committed.tracks()[0].clips()[rt.state.clip]
                .fade_out()
                .get(),
            384
        );
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.with_window(editor, |w| {
            open(w, "101");
            w.window_focus(false);
            w.frame(0.016);
            assert!(w.state.edit.fade_entry.is_none());
            assert!(w.find("inspector-fade-out-entry").is_none());
            open(w, "102");
        })
        .unwrap();
        // Before the secondary window drains its blur, main Escape must
        // still leave Mixer rather than consume another window's draft.
        rt.window_focus(true);
        rt.update(|_, tx| assert!(tx.focus_within("play")));
        context_key(&mut rt, Key::Escape);
        assert!(rt.state.page == crate::Page::Arrange);
        rt.with_window(editor, |w| open(w, "103")).unwrap();
        assert!(rt.request_close_window(editor));
        assert!(!rt.state.layout.float_editor);
        assert!(rt.state.edit.fade_entry.is_none());
        assert!(std::sync::Arc::ptr_eq(&committed, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn inspector_name_rejects_stale_undo_and_accepts_one_edit() -> anyhow::Result<()> {
        let mut rt = inspector_runtime()?;
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        let track = &before.tracks()[rt.state.track];
        let original = &track.clips()[rt.state.clip];
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let open = |rt: &mut Runtime<Studio>, value: &str| {
            rt.click("inspector-name");
            // Commit the replacement text field before sending input to it.
            rt.frame(0.016);
            rt.update(|_, tx| assert!(tx.focus_within("inspector-name-entry")));
            rt.paste(value);
            rt.frame(0.016);
            assert_eq!(
                rt.state.edit.rename_entry.as_ref().unwrap().edit.text,
                value
            );
        };
        open(&mut rt, "Stale name");
        rt.update(|s, _| {
            s.song.ctl.rename_track(track.id(), "Temporary").unwrap();
            assert!(s.song.ctl.undo().unwrap());
        });
        rt.frame(0.016);
        context_key(&mut rt, rune::Key::Enter);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.state.notice.contains("changed"), "{}", rt.state.notice);
        assert!(rt.state.edit.rename_entry.is_none());
        open(&mut rt, "   ");
        context_key(&mut rt, rune::Key::Enter);
        assert_eq!(
            rt.state
                .edit
                .rename_entry
                .as_ref()
                .unwrap()
                .rejected
                .as_deref(),
            Some("   ")
        );
        assert!(
            rt.state.notice.contains("single-line"),
            "{}",
            rt.state.notice
        );
        context_key(&mut rt, rune::Key::Escape);
        assert!(rt.state.edit.rename_entry.is_none());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        open(&mut rt, "Lead · 窓 03");
        context_key(&mut rt, rune::Key::Enter);
        let updated = rt
            .state
            .song
            .doc()
            .track(track.id())
            .unwrap()
            .clip(original.id())
            .unwrap();
        assert_eq!(updated.name(), "Lead · 窓 03");
        assert_eq!(updated.media(), original.media());
        assert_eq!(
            updated.passthrough().as_json(),
            original.passthrough().as_json()
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    fn inspector_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 900., 200., 1.);
                el().size(900., 200.).child(p.detail(s, 900., 200.))
            },
            (900., 200.),
            Env::new(true, 1.),
        ))
    }

    #[test]
    fn gain_drag_cancels_and_commits_only_on_release() -> anyhow::Result<()> {
        let mut rt = inspector_runtime()?;
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let gain = |s: &Studio| {
            s.song.doc().tracks()[s.track].clips()[s.clip]
                .gain_db()
                .get()
        };
        let initial = gain(&rt.state);
        rt.pointer_down(110., 90.);
        rt.pointer_move(130., 90.);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.pointer_down(110., 90.);
        rt.pointer_move(120., 90.);
        rt.pointer_move(125., 90.);
        rt.frame(0.016);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.pointer_up(125., 90.);
        rt.frame(0.016);
        assert_eq!(gain(&rt.state), initial + 1.5);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        Ok(())
    }

    #[test]
    fn inspector_sample_line_distinguishes_samples_from_bars() -> anyhow::Result<()> {
        let mut rt = inspector_runtime()?;
        rt.frame(0.);
        let elements = rt.elements();
        let text = |needle: &str| {
            elements
                .iter()
                .find(|e| e.text.as_deref().is_some_and(|t| t.contains(needle)))
        };
        // The musical timing line is labeled in bars.
        let bars = text("bars").expect("musical timing line");
        assert!(
            bars.text
                .as_deref()
                .is_some_and(|t| t.contains("2.00 bars")),
            "clip length reads in bars: {:?}",
            bars.text
        );
        // The sample-accurate line names its unit explicitly: at 120 bpm and
        // 48 kHz the 7680-tick fixture clip consumes exactly 192000 frames.
        let samples = text("samples").expect("sample-accurate line");
        assert_eq!(
            samples.text.as_deref(),
            Some("Length 192000 samples \u{00b7} offset 0 \u{00b7} 48 kHz"),
            "sample length, source offset and native rate are explicit"
        );
        assert!(
            !samples.text.as_deref().unwrap().contains("bars"),
            "the two unit systems never mix on one line"
        );
        assert!(
            samples.rect[1] > bars.rect[1],
            "sample detail reads below the musical timing"
        );
        // The sample line never overlaps any other text and stays inside the
        // inspector panel even at compact heights.
        for other in &elements {
            if other.text.is_some() && !std::ptr::eq(other, samples) && other.rect[1] < 260. {
                let overlap = samples.rect[0] < other.rect[0] + other.rect[2]
                    && other.rect[0] < samples.rect[0] + samples.rect[2]
                    && samples.rect[1] < other.rect[1] + other.rect[3]
                    && other.rect[1] < samples.rect[1] + samples.rect[3];
                assert!(
                    !overlap,
                    "sample line {:?} overlaps {:?}",
                    samples.rect,
                    (other.rect, other.text.as_deref())
                );
            }
        }
        Ok(())
    }

    #[test]
    fn inspector_sample_line_survives_compact_and_yields_when_short() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        // Compact inspector (h = 160): the sample line sits clear of the gain
        // rows, inside the panel, still fully labeled.
        let mut compact = Runtime::new(
            Studio::new(Score::load(&path, true)?),
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 900., 160., 1.);
                el().size(900., 160.).child(p.detail(s, 900., 160.))
            },
            (900., 160.),
            Env::new(true, 1.),
        );
        compact.frame(0.);
        let elements = compact.elements();
        let samples = elements
            .iter()
            .find(|e| e.text.as_deref().is_some_and(|t| t.contains("samples")))
            .expect("compact inspector keeps the sample line");
        assert_eq!(
            samples.text.as_deref(),
            Some("Length 192000 samples \u{00b7} offset 0 \u{00b7} 48 kHz")
        );
        let rows: Vec<_> = elements
            .iter()
            .filter(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("dB") || t == "Clip gain" || t == "Track volume")
            })
            .collect();
        assert!(!rows.is_empty(), "gain rows are mounted");
        for row in &rows {
            let overlap = samples.rect[0] < row.rect[0] + row.rect[2]
                && row.rect[0] < samples.rect[0] + samples.rect[2]
                && samples.rect[1] < row.rect[1] + row.rect[3]
                && row.rect[1] < samples.rect[1] + samples.rect[3];
            assert!(
                !overlap,
                "sample line {:?} overlaps row {:?}",
                samples.rect,
                (row.rect, row.text.as_deref())
            );
        }
        assert!(
            samples.rect[1] + samples.rect[3] <= 160.,
            "sample line stays inside the compact panel: {:?}",
            samples.rect
        );
        // Short inspector (h = 130): the rows crowd the bottom, so the
        // supplementary sample line yields entirely instead of overlapping.
        let mut short = Runtime::new(
            Studio::new(Score::load(&path, true)?),
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 900., 130., 1.);
                el().size(900., 130.).child(p.detail(s, 900., 130.))
            },
            (900., 130.),
            Env::new(true, 1.),
        );
        short.frame(0.);
        assert!(
            short
                .elements()
                .iter()
                .all(|e| !e.text.as_deref().is_some_and(|t| t.contains("samples"))),
            "the supplementary sample line yields when space runs out"
        );
        Ok(())
    }

    #[test]
    fn inspector_sample_math_is_exact_at_44k1_and_48k() {
        // The 7680-tick fixture clip at 120 bpm: exactly four seconds.
        assert_eq!(length_frames(7680, 120., 48_000), 192000);
        assert_eq!(length_frames(7680, 120., 44_100), 176400);
        // One tick is an exact integer at 48 kHz but not at 44.1 kHz, where
        // the display rounds to the nearest frame instead of truncating.
        assert_eq!(length_frames(1, 120., 48_000), 25);
        assert_eq!(length_frames(1, 120., 44_100), 23);
        // Rounding applies to the whole length, never accumulated per tick:
        // two ticks at 44.1 kHz are 45.9375 frames and round to 46, not 2*23.
        assert_eq!(length_frames(2, 120., 44_100), 46);
    }

    fn arrangement_drag_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                el().size(1100., 620.)
                    .child(p.arrangement(s, 1000., 620.).absolute(0., 0.))
                    .child(
                        el().key("test-drag-source")
                            .absolute(1050., 10.)
                            .size(30., 30.)
                            .drag_payload(super::super::browser::BrowserFileDrag {
                                path: PathBuf::from("drag-feedback.wav"),
                                project: None,
                            }),
                    )
            },
            (1100., 620.),
            Env::new(true, 1.),
        ))
    }

    #[test]
    fn compact_lane_height_and_mix_drags_preserve_selection_and_cancel() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut song = Score::load(&path, true)?;
        song.ctl.add_track("Fifth")?;
        song.ctl.add_track("Sixth")?;
        song.reindex();
        let mut rt = Runtime::new(
            Studio::new(song),
            crate::view,
            (1024., 576.),
            Env::new(true, 1.),
        );
        rt.window_focus(true);
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        let selected = rt.state.track;
        let id = before.tracks()[selected].id();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let volume = format!("lane-Volume-{id}");
        let pan = format!("lane-Pan-{id}");
        assert!(rt.find(&pan).is_none());
        rt.click("lane-height");
        rt.frame(0.25);
        rt.settle_all();
        assert!(rt.find(&pan).is_some());
        for name in [&volume, &pan] {
            let (x, y) = rt.find(name).unwrap();
            rt.pointer_down(x, y);
            rt.frame(0.016);
            rt.pointer_move(x + 14., y);
            rt.frame(0.016);
            rt.cancel_pointer();
            rt.frame(0.016);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            assert_eq!(rt.state.track, selected);
        }
        let (x, y) = rt.find(&volume).unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x - 12., y);
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        rt.pointer_up(x - 12., y);
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let db = |doc: &rizz_core::Document| doc.track(id).unwrap().volume_db().get();
        assert_eq!(db(rt.state.song.doc()), db(&before) - 3.);
        assert!(rt.state.song.ctl.undo()?);
        rt.click("lane-height");
        rt.frame(0.25);
        assert_eq!(rt.state.visible_rows.get(), 4);
        assert_eq!(rt.state.track, selected);
        Ok(())
    }

    #[test]
    fn compact_lane_switches_address_their_own_track_and_keep_fades() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut song = Score::load(&path, true)?;
        song.ctl.add_track("Fifth")?;
        song.ctl.add_track("Sixth")?;
        song.reindex();
        let mut rt = Runtime::new(
            Studio::new(song),
            crate::view,
            (1024., 576.),
            Env::new(true, 1.),
        );
        rt.window_focus(true);
        rt.frame(0.);
        let id = rt.state.song.doc().tracks()[1].id();
        let selected = rt.state.track;
        let before = rt.state.song.doc().tracks()[1].mute();
        for key in ["M", "S", "R"] {
            assert!(rt.find(&format!("lane-{key}-{id}")).is_some());
        }
        let bounds = |part: &str| rt.presented(&format!("lane-{part}-{id}")).unwrap().0;
        let [x, y, w, h] = rt.presented(&format!("track-{id}")).unwrap().0;
        let mut edge = x;
        for part in ["number", "Volume", "fx", "M", "S", "R"] {
            let [l, t, a, b] = bounds(part);
            assert!(
                l >= edge && l + a <= x + w && t >= y && t + b <= y + h,
                "{part} outside header"
            );
            edge = l + a;
        }
        let arm = format!("lane-R-{id}");
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some(&arm)
                && e.label
                    .as_deref()
                    .is_some_and(|name| name.contains("Set up audio input"))
        }));
        assert!(rt.find("inspector-fade-in").is_some());
        rt.click(&format!("lane-M-{id}"));
        rt.frame(0.016);
        assert_eq!(rt.state.track, selected);
        assert_ne!(rt.state.song.doc().tracks()[1].mute(), before);
        rt.click(&format!("lane-R-{id}"));
        rt.frame(0.016);
        assert_eq!(rt.state.track, 1);
        assert!(rt.state.timeline.recording && !rt.state.record.active());
        Ok(())
    }

    #[test]
    fn arrangement_names_clear_the_mix_row_and_solo_lights_its_own_switch() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        for (window, compact) in [((1024., 576.), true), ((1440., 900.), false)] {
            let mut song = Score::load(&path, true)?;
            song.ctl.add_track("Fifth")?;
            let id = song.ctl.add_track("Copper Kite Lead")?;
            song.reindex();
            let mut state = Studio::new(song);
            state.style = Style::Precision;
            state.first = state.song.doc().tracks().len() - 1;
            let mut rt = Runtime::new(state, crate::view, window, Env::new(true, 1.));
            rt.window_focus(true);
            rt.frame(0.);
            let elements = rt.elements();
            let part = |key: &str| {
                let key = format!("lane-{key}-{id}");
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key.as_str()))
                    .unwrap()
            };
            let [x, y, width, height] = elements
                .iter()
                .find(|e| e.text.as_deref() == Some("Copper Kite Lead"))
                .unwrap()
                .rect;
            let [_, row, _, target] = part("Volume").rect;
            assert!(width >= if compact { 150. } else { 116. });
            assert!(y + height <= row && target >= if compact { 20. } else { 24. });
            if !compact {
                assert!(x + width <= part("fx").rect[0]);
            }
            let secondary = if compact { "fx" } else { "Pan" };
            let mut edge = 0.;
            for key in ["Volume", secondary, "M", "S", "R"] {
                let [left, top, w, h] = part(key).rect;
                assert!(
                    left >= edge && top == row && h == target,
                    "{key} at {window:?}"
                );
                edge = left + w;
            }
            let selected = rt.state.track;
            let solo = format!("lane-S-{id}");
            rt.click(&solo);
            rt.frame(0.016);
            rt.settle_all();
            assert_eq!(rt.state.track, selected);
            assert!(rt.state.song.doc().track(id).unwrap().solo());
            let lit = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(solo.as_str()))
                .unwrap();
            assert_ne!(lit.fill, part("S").fill);
        }
        Ok(())
    }

    #[test]
    fn transport_settings_and_stop_fit_at_compact_breakpoints() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        for w in [
            770., 900., 979., 980., 999., 1000., 1024., 1056., 1100., 1171., 1440.,
        ] {
            let mut state = Studio::new(Score::load(&path, true)?);
            state.zoom = 2;
            state.settings.hide_overview = false;
            let mut rt = Runtime::new(
                state,
                |s: &Studio, cx: &mut Cx<Studio>| {
                    let (width, height) = cx.window_size();
                    Palette::new(s.style, width, height, 1.).header(s, width)
                },
                (w, 620.),
                Env::new(true, 1.),
            );
            rt.frame(0.);
            let rect = |key: &str| rt.presented(key).unwrap().0;
            let [x, _, width, _] = rect("transport-output");
            let pos = rect("transport-position");
            assert!(pos[0] + pos[2] <= x && x + width <= w - 158., "{w}");
            let [left, _, span, _] = rect("transport-group");
            assert!(left <= rect("tempo-readout")[0] && left + span <= x, "{w}");
            assert!(pos[0] + pos[2] <= left + span);
            if w >= 900. {
                let mut edge = 0.;
                for key in ["record-here", "lane-height", "song-overview", "zoom-out"] {
                    let [l, _, size, _] = rect(key);
                    assert!(l >= edge, "{key} at {w}");
                    edge = l + size;
                }
            }
            let stop = rect("stop");
            assert_eq!(stop, [stop_bounds(w, 1.)[0], 44., 32., 28.]);
            assert!(rect("play")[0] + rect("play")[2] <= stop[0]);
            assert!(rt.elements().iter().any(|e| {
                e.key.as_deref() == Some("transport-output")
                    && matches!(e.label.as_deref(), Some("Settings" | "Audio settings"))
            }));
        }
        Ok(())
    }

    #[test]
    fn compact_transport_projects_stereo_peaks_and_keeps_offline_setup() -> anyhow::Result<()> {
        use rizz_core::engine_api::{MeterFrame, MeterTarget};
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut rt = Runtime::new(
            Studio::new(Score::load(&path, true)?),
            |s: &Studio, _: &mut Cx<Studio>| {
                Palette::new(s.style, 1024., 576., 1.).header(s, 1024.)
            },
            (1024., 576.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let rect = |key: &str| rt.presented(key).unwrap().0;
        assert_eq!(rect("transport-output"), [780., 44., 78., 28.]);
        let icon = rect("transport-offline");
        let caption = rect("transport-setup-label");
        assert!(icon[0] + icon[2] + 4. <= caption[0] && caption[0] + caption[2] <= 858.);
        assert_eq!(rect("stop"), [570., 44., 32., 28.]);
        assert_eq!(rect("transport-meter-l"), [648., 60., 117., 5.]);
        assert_eq!(rect("transport-meter-r"), [648., 68., 117., 5.]);
        let beats = rect("transport-beats");
        assert!(beats[0] + beats[2] <= rect("transport-home")[0]);
        // The silent driver can still report engine peaks. It must never
        // present those measurements as a working speaker connection.
        rt.update(|s, tx| {
            let mut info = s.song.ctl.telemetry();
            info.status.playing = true;
            info.master = Some(MeterFrame {
                target: MeterTarget::Master,
                peak_l: 0.1,
                peak_r: 0.01,
                rms_l: 0.,
                rms_r: 0.,
            });
            crate::publish_transport(s, info, false, tx);
        });
        rt.frame(0.016);
        assert!((rt.state.master[0].get()[0] + 39.).abs() < 0.001);
        assert!((rt.state.master[1].get()[0] + 78.).abs() < 0.001);
        assert!(rt.find("transport-offline").is_some());
        rt.click("transport-output");
        rt.frame(0.016);
        assert!(rt.state.page == crate::Page::Settings);
        Ok(())
    }

    #[test]
    fn compact_record_here_fits_between_scroll_and_zoom() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut state = Studio::new(Score::load(&path, true)?);
        state.page = crate::Page::Arrange;
        let mut rt = Runtime::new(
            state,
            |s: &Studio, _: &mut Cx<Studio>| Palette::new(s.style, 640., 620., 1.).header(s, 640.),
            (640., 620.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let rect = |key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect
        };
        let down = rect("tracks-down");
        let tempo = rect("tempo-readout");
        assert!(tempo[0] + tempo[2] <= rect("play")[0]);
        let record = rect("record-here");
        assert!(down[0] + down[2] <= record[0]);
        assert!(record[0] + record[2] <= rect("zoom-out")[0]);
        Ok(())
    }

    #[test]
    fn record_here_keeps_latest_stopped_seek_across_stale_frames() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut state = Studio::new(Score::load(&path, true)?);
        state.page = crate::Page::Arrange;
        let mut rt = Runtime::new(
            state,
            |s: &Studio, _: &mut Cx<Studio>| {
                Palette::new(s.style, 1000., 620., 1.).header(s, 1000.)
            },
            (1000., 620.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let feedback = |s: &mut Studio, tx: &mut rune::Tx, playing, tick| {
            let mut info = s.song.ctl.telemetry();
            info.transport_revision = s.song.ctl.requested_transport().0;
            info.status.playing = playing;
            info.position_ticks = tick;
            crate::publish_transport(s, info, false, tx);
            assert_eq!(s.frame.as_ref().unwrap().position_ticks, tick);
        };
        rt.update(|s, tx| {
            s.select_track(2);
            for tick in [3840, 960, 3840] {
                s.seek(tick);
                assert_eq!(s.position, tick);
            }
            feedback(s, tx, false, 3840);
            feedback(s, tx, false, 960);
            assert_eq!(s.position, 3840);
            s.seek(-1);
            assert!(!s.notice.is_empty());
            feedback(s, tx, false, 960);
            assert_eq!(s.position, 3840);
        });
        rt.frame(0.016);
        rt.click("record-here");
        rt.frame(0.016);
        assert!(rt.state.page == crate::Page::Record);
        assert_eq!((rt.state.track, rt.state.position), (2, 3840));
        rt.update(|s, tx| {
            s.toggle(); // accept Play before simulating its callback
            assert!(s.song.ctl.requested_transport().1);
            feedback(s, tx, true, 4100);
            assert_eq!(s.position, 4100);
            s.toggle();
            feedback(s, tx, true, 4200);
            feedback(s, tx, false, 3840);
            assert_eq!(s.position, 4100);
            s.stop_transport();
            feedback(s, tx, false, 4100);
            assert_eq!(s.position, 0);
        });
        Ok(())
    }

    #[test]
    fn empty_lane_click_places_snapped_cursor_without_editing() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.update(|s, _| {
            s.song.end = 38400.;
            s.zoom = 2;
            s.left = 9600.;
            s.select_track(0);
        });
        rt.frame(0.);
        let doc = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let key = format!("lane-{}", doc.tracks()[2].id());
        let lane = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .unwrap()
            .rect;
        // The fixture ends at 15360. Just beyond mid-screen snaps back to 19200.
        let x = lane[0] + lane[2] * 0.503;
        let y = lane[1] + lane[3] * 0.5;
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!((rt.state.track, rt.state.position), (2, 19200));
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn arrangement_clip_edges_modified_vertical_arrows_never_select_or_move() -> anyhow::Result<()>
    {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let send = |rt: &mut Runtime<Studio>, key, mods| {
            let event = KeyEvent { key, mods };
            rt.key(event.clone());
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };
        for page in [super::super::Page::Arrange, super::super::Page::Edit] {
            rt.update(|s, tx| {
                s.switch(page);
                s.select_clip(0, 0);
                tx.focus("arrangement", true);
            });
            rt.frame(0.016);
            let doc = rt.state.song.doc().clone();
            let revision = rt.state.song.ctl.document_revision();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let position = rt.state.position;
            for (ctrl, cmd, logo) in [
                (true, true, false),
                (true, false, false),
                (false, true, true),
                (false, true, false),
            ] {
                for shift in [true, false] {
                    for key in [Key::Down, Key::Up] {
                        send(
                            &mut rt,
                            key,
                            rune::Mods {
                                ctrl,
                                cmd,
                                logo,
                                shift,
                                ..Default::default()
                            },
                        );
                        assert_eq!((rt.state.track, rt.state.clip), (0, 0));
                        assert_eq!(rt.state.position, position);
                        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
                        assert_eq!(rt.state.song.ctl.document_revision(), revision);
                        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
                    }
                }
            }
            // Prove the same focused surface actually receives the arrow.
            let plain = KeyEvent {
                key: Key::Down,
                mods: Default::default(),
            };
            rt.key(plain.clone());
            rt.key_up(plain);
            rt.frame(0.016);
            assert_eq!(rt.state.track, 1, "{}", rt.state.notice);
            if rt.state.page == super::super::Page::Edit {
                assert_eq!(
                    rt.state.selected().unwrap().id(),
                    doc.tracks()[0].clips()[0].id()
                );
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
                assert!(rt.state.song.ctl.undo()?);
            }
            assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn arrangement_clip_edges_walk_ties_without_nudging_in_edit() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let first = rt.state.song.doc().tracks()[0].clips()[0].id();
        rt.update(|s, tx| {
            s.run(|ctl| ctl.trim_clip(first, rizz_core::edit::TrimEdge::End, -1920));
            assert!(s.notice.is_empty(), "{}", s.notice);
            s.switch(super::super::Page::Edit);
            tx.focus("arrangement", true);
        });
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let revision = rt.state.song.ctl.document_revision();
        let selected = (rt.state.track, rt.state.clip);
        let walk = |rt: &mut Runtime<Studio>, key, cmd| {
            let event = KeyEvent {
                key,
                mods: rune::Mods {
                    ctrl: true,
                    cmd,
                    ..Default::default()
                },
            };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
            rt.state.position
        };
        assert_eq!(walk(&mut rt, Key::Left, false), 0);
        assert_eq!(walk(&mut rt, Key::Right, true), 5760);
        assert_eq!(walk(&mut rt, Key::Right, false), 7680);
        assert_eq!(walk(&mut rt, Key::Right, true), 15360);
        assert_eq!(walk(&mut rt, Key::Right, false), 15360);
        assert_eq!(walk(&mut rt, Key::Left, true), 7680);
        rt.state.lost = true;
        assert_eq!(walk(&mut rt, Key::Left, false), 7680);
        assert_eq!(selected, (rt.state.track, rt.state.clip));
        assert_eq!(revision, rt.state.song.ctl.document_revision());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn forge_preset_drag_is_accepted_by_arrangement_lanes() -> anyhow::Result<()> {
        let song_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = crate::Score::load(&song_path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                el().size(1100., 620.)
                    .child(p.arrangement(s, 1000., 620.).absolute(0., 0.))
                    .child(
                        el().key("test-forge-drag-source")
                            .absolute(1050., 10.)
                            .size(30., 30.)
                            .drag_payload(super::super::browser::BrowserForgeDrag {
                                preset: rizz_dsp::forge::presets::ALL[0].name,
                            }),
                    )
            },
            (1100., 620.),
            Env::new(true, 1.),
        );
        rt.frame(0.0);
        rt.pointer_down(1065., 25.);
        rt.pointer_move(1025., 25.);
        assert!(rt.is_app_dragging());
        rt.pointer_move(500., 100.);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.edit.file_drop.is_some(),
            "Forge presets use the same honest arrangement insertion target as audio files"
        );
        assert!(rt.find("file-drop-lane").is_some());
        assert!(
            rt.find("file-drop-position").is_none(),
            "an instrument preset has no timeline insertion position"
        );
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(rt.state.edit.file_drop, None);

        super::super::browser_forge::apply_drop(
            &mut rt.state,
            rizz_dsp::forge::presets::ALL[0].name,
            None,
        );
        assert_eq!(rt.state.notice, "Drop the preset on an existing track");
        assert!(
            !rt.state.song.ctl.forge_edit_active(),
            "the empty arrangement area must not mean the selected track"
        );
        Ok(())
    }

    #[test]
    fn browser_drag_hover_shows_and_clears_arrangement_insertion_feedback() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.0);
        rt.pointer_down(1065., 25.);
        rt.pointer_move(1025., 25.);
        assert!(
            rt.is_app_dragging(),
            "test source crosses the payload drag threshold"
        );

        rt.pointer_move(500., 100.);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.edit.file_drop.is_some(),
            "hovering the arrangement records an insertion target"
        );
        assert!(rt.find("file-drop-lane").is_some());
        assert!(rt.find("file-drop-position").is_some());
        assert!(rt.find("file-drop-flag").is_some());

        // Insertion feedback is direct manipulation: its frame must not chase
        // the pointer on the default layout spring.
        rt.pointer_move(900., 100.);
        rt.frame(2.0 / 60.0);
        let (rect, _) = rt
            .presented("file-drop-position")
            .expect("drop position remains visible while hovering");
        let target = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("file-drop-position"))
            .map(|e| e.target)
            .unwrap_or(rect);
        assert!(
            (rect[0] - target[0]).abs() < 0.01,
            "insertion line should reach its retargeted x immediately: rect={rect:?} target={target:?}"
        );

        rt.pointer_move(1050., 100.);
        rt.frame(2.0 / 60.0);
        assert_eq!(
            rt.state.edit.file_drop, None,
            "leaving the arrangement clears the insertion target"
        );
        assert!(rt.find("file-drop-position").is_none());
        rt.pointer_up(1050., 100.);
        rt.frame(3.0 / 60.0);
        assert!(!rt.is_app_dragging());
        Ok(())
    }

    fn context_key(rt: &mut Runtime<Studio>, k: Key) {
        let event = KeyEvent::from(k);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn first_clip_center(rt: &Runtime<Studio>) -> (String, f32, f32) {
        let element = rt
            .elements()
            .into_iter()
            .find(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("clip-"))
                    && !element.exiting
                    && element.rect[2] > 4.
                    && element.rect[3] > 4.
            })
            .expect("fixture arrangement has a visible clip");
        (
            element.key.clone().unwrap_or_default(),
            element.rect[0] + element.rect[2] * 0.5,
            element.rect[1] + element.rect[3] * 0.5,
        )
    }

    fn right_click(rt: &mut Runtime<Studio>, x: f32, y: f32) {
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.016);
    }

    #[test]
    fn trim_grips_are_named_accessible_nonfocusable_buttons() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let clips: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("clip-") && !k.contains("trim"))
                    && !e.exiting
                    && e.rect[2] > 30.
            })
            .collect();
        assert!(!clips.is_empty(), "wide fixture clips exist");
        let elements = rt.elements();
        let mut names = std::collections::HashSet::new();
        for clip in &clips {
            let id = clip.key.as_deref().unwrap().trim_start_matches("clip-");
            for suffix in ["start", "end"] {
                let key = format!("trim-clip-{id}-{suffix}");
                let Some(grip) = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key.as_str()))
                else {
                    continue;
                };
                assert!(!grip.focusable, "{key} must stay out of the tab order");
                let name = grip.label.clone().unwrap_or_default();
                assert!(
                    name.contains("Trim") && name.contains("bar"),
                    "{key} carries a descriptive unique name, got {name:?}"
                );
                assert!(names.insert(name), "grip names must be unique");
            }
        }
        assert!(!names.is_empty(), "at least one grip is exposed");
        Ok(())
    }

    #[test]
    fn clip_edge_drag_previews_then_commits_one_grid_trim() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let element = rt
            .elements()
            .into_iter()
            .find(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("clip-"))
                    && !element.exiting
                    && element.rect[2] > 30.
            })
            .expect("wide fixture clip exists");
        let key = element.key.clone().expect("clip key");
        let id = rt.state.song.doc().tracks()[0].clips()[0].id();
        let before = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let x = element.rect[0] + 2.;
        let y = element.rect[1] + element.rect[3] * 0.5;
        assert_eq!(key, format!("clip-{id}"));

        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert!(
            rt.state.edit.trim_drag.is_some(),
            "the left grip starts a trim gesture"
        );
        rt.pointer_move(x + 32., y);
        rt.frame(0.016);
        assert!(
            rt.state.edit.ghost.as_ref().is_some_and(|g| g.len() == 1),
            "moving the edge previews exactly one trimmed clip"
        );
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0].start(),
            before.start(),
            "the document is untouched until pointer-up"
        );
        rt.pointer_up(x + 32., y);
        rt.frame(0.016);
        let after = rt.state.song.doc().tracks()[0].clips()[0].clone();
        assert!(rt.state.edit.trim_drag.is_none());
        assert!(rt.state.edit.ghost.is_none());
        assert_eq!(after.end(), before.end(), "left trim keeps the end fixed");
        assert!(
            after.start() > before.start(),
            "dragging the left edge right trims the clip: {}",
            rt.state.notice
        );
        let grid = rt.state.drag_step();
        assert_eq!(
            (after.start().get() - before.start().get()) % grid,
            0,
            "unmodified edge drags snap to the arrangement grid"
        );
        assert!(
            rt.state.song.ctl.undo()?,
            "one undo step is enough for the whole edge drag"
        );
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0].start(),
            before.start()
        );
        Ok(())
    }

    /// Fade grips ride the top corners of a wide clip: discoverable,
    /// named and out of the tab order exactly like the trim grips.
    #[test]
    fn fade_grips_are_named_accessible_nonfocusable_buttons() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let clips: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("clip-") && !k.contains("trim"))
                    && !e.exiting
                    && e.rect[2] > 30.
            })
            .collect();
        assert!(!clips.is_empty(), "wide fixture clips exist");
        let elements = rt.elements();
        let mut names = std::collections::HashSet::new();
        for clip in &clips {
            let id = clip.key.as_deref().unwrap().trim_start_matches("clip-");
            for suffix in ["in", "out"] {
                let key = format!("fade-clip-{id}-{suffix}");
                let Some(grip) = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key.as_str()))
                else {
                    continue;
                };
                assert!(!grip.focusable, "{key} must stay out of the tab order");
                let name = grip.label.clone().unwrap_or_default();
                assert!(
                    name.contains("Fade") && name.contains("bar"),
                    "{key} carries a descriptive unique name, got {name:?}"
                );
                assert!(names.insert(name), "grip names must be unique");
            }
        }
        assert!(!names.is_empty(), "at least one fade grip is exposed");
        Ok(())
    }

    /// Dragging the fade-in handle right shows a linked preview on the clip
    /// while the document stays untouched, then commits exactly one undoable
    /// fade edit on release; the untouched end survives intact.
    #[test]
    fn fade_in_handle_drag_previews_then_commits_one_undo() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let clip = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let id = clip.id();
        let key = format!("fade-clip-{id}-in");
        let grip = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()) && !e.exiting)
            .expect("the fade-in grip is mounted on a wide clip");
        let x = grip.rect[0] + grip.rect[2] * 0.5;
        let y = grip.rect[1] + grip.rect[3] * 0.5;
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();

        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert!(
            rt.state.edit.fade_drag.is_some(),
            "the top-corner grip starts a fade gesture"
        );
        rt.pointer_move(x + 48., y);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0].fade_in(),
            clip.fade_in(),
            "the document is untouched until pointer-up"
        );
        assert!(
            rt.state
                .edit
                .fade_drag
                .as_ref()
                .is_some_and(|drag| drag.lengths().0 != clip.fade_in().get()),
            "the drag previews a bounded fade length linked to the pointer"
        );
        rt.pointer_move(x + 48., y);
        rt.pointer_up(x + 48., y);
        rt.frame(0.016);
        let after = rt.state.song.doc().tracks()[0].clips()[0].clone();
        assert!(rt.state.edit.fade_drag.is_none());
        assert!(
            after.fade_in() > clip.fade_in(),
            "dragging the fade-in handle right lengthens the fade-in: {}",
            rt.state.notice
        );
        assert_eq!(
            after.fade_out(),
            clip.fade_out(),
            "the untouched end survives the commit intact"
        );
        assert_eq!(
            after.fade_shape(),
            clip.fade_shape(),
            "the committed edit preserves the fade shape"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before + 1,
            "the whole drag is exactly one undo entry"
        );
        assert!(rt.state.song.ctl.undo()?, "one undo reverts the drag");
        let reverted = rt.state.song.doc().tracks()[0].clips()[0].clone();
        assert_eq!(reverted.fade_in(), clip.fade_in());
        assert_eq!(reverted.fade_out(), clip.fade_out());
        Ok(())
    }

    /// Dragging the fade-out handle left lengthens the fade-out, clamped
    /// against the other end, and cancelling mid-travel restores BOTH ends
    /// exactly — no partial write, no undo entry.
    #[test]
    fn fade_out_drag_clamps_and_cancel_restores_both_ends() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let clip = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let id = clip.id();
        // Give the clip a real fade-out first so cancellation has something
        // meaningful to preserve on the untouched end.
        let existing_out = clip.length().get() / 4;
        rt.state
            .song
            .ctl
            .set_fade(id, 0, existing_out, clip.fade_shape())?;
        rt.frame(0.016);
        let key = format!("fade-clip-{id}-out");
        let grip = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()) && !e.exiting)
            .expect("the fade-out grip is mounted on a wide clip");
        let x = grip.rect[0] + grip.rect[2] * 0.5;
        let y = grip.rect[1] + grip.rect[3] * 0.5;

        // A long leftward travel clamps against the clip length instead of
        // crossing into the other end or going negative.
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x - 2000., y);
        rt.frame(0.016);
        rt.pointer_up(x - 2000., y);
        rt.frame(0.016);
        let faded = rt.state.song.doc().tracks()[0].clips()[0].clone();
        assert!(
            faded.fade_out().get() <= faded.length().get() - faded.fade_in().get(),
            "fade-out is clamped so both ends fit inside the clip"
        );
        assert!(
            faded.fade_out().get() > existing_out,
            "the leftward drag lengthened the fade-out"
        );
        assert_eq!(faded.fade_in().get(), 0, "the fade-in end is untouched");

        // Cancel mid-travel: both ends stay exactly as committed above and
        // the undo history gains nothing.
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x - 32., y);
        rt.frame(0.016);
        assert!(rt.state.edit.fade_drag.is_some());
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(
            rt.state.edit.fade_drag.is_none(),
            "cancel drops the gesture"
        );
        let cancelled = rt.state.song.doc().tracks()[0].clips()[0].clone();
        assert_eq!(
            cancelled.fade_in(),
            faded.fade_in(),
            "cancel restores the fade-in end exactly"
        );
        assert_eq!(
            cancelled.fade_out(),
            faded.fade_out(),
            "cancel restores the fade-out end exactly"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before,
            "a cancelled drag never reaches the undo history"
        );
        Ok(())
    }

    /// Alt-drag slips the source window inside the media: the clip never
    /// moves on the timeline, the waveform preview and sample feedback
    /// follow the pointer while the document stays untouched, and release
    /// commits exactly one undoable slip.
    #[test]
    fn alt_drag_slips_source_with_feedback_and_commits_one_undo() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        // The fixture clip exactly consumes its media — trim the end halfway
        // so later material exists for the window to slip into.
        let id = rt.state.song.doc().tracks()[0].clips()[0].id();
        let full = rt.state.song.doc().tracks()[0].clips()[0].length().get();
        rt.state
            .song
            .ctl
            .trim_clip(id, rizz_core::edit::TrimEdge::End, -full / 2)?;
        // Programmatic edits bypass the runtime's invalidation: without this
        // the layout lags a frame behind the document.
        rt.invalidate();
        rt.frame(0.016);
        let clip = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let element = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(format!("clip-{id}").as_str()) && !e.exiting)
            .expect("fixture clip is mounted");
        let x = element.rect[0] + element.rect[2] * 0.5;
        let y = element.rect[1] + element.rect[3] * 0.5;
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();

        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::ALT));
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert!(
            rt.state.edit.slip_drag.is_some(),
            "alt-drag starts a slip gesture"
        );
        assert!(
            rt.state.edit.drag.is_none(),
            "alt-drag never starts a clip move"
        );
        // Dragging left pulls the content left: the fixed window hears later
        // material, so the source offset increases.
        rt.pointer_move(x - 64., y);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0].source_offset(),
            clip.source_offset(),
            "the document is untouched until pointer-up"
        );
        assert!(
            rt.state
                .edit
                .slip_drag
                .as_ref()
                .is_some_and(|drag| drag.delta() > 0),
            "the preview window slides with the pointer"
        );
        assert!(
            rt.elements().iter().any(|e| !e.exiting
                && e.key.as_deref() == Some(format!("clip-slip-feedback-{id}").as_str())),
            "the drag exposes live sample-offset feedback on the clip"
        );
        rt.pointer_up(x - 64., y);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::NONE));
        rt.frame(0.016);
        let after = rt.state.song.doc().tracks()[0].clips()[0].clone();
        assert!(rt.state.edit.slip_drag.is_none());
        assert!(
            after.source_offset() > clip.source_offset(),
            "the slip commits a later source window: {}",
            rt.state.notice
        );
        assert_eq!(after.start(), clip.start(), "the clip never moves");
        assert_eq!(after.length(), clip.length(), "the window never resizes");
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before + 1,
            "the whole slip is exactly one undo entry"
        );
        assert!(rt.state.song.ctl.undo()?, "one undo reverts the slip");
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0].source_offset(),
            clip.source_offset()
        );
        Ok(())
    }

    /// The window stops at the material bounds in both directions and a
    /// cancelled slip writes nothing at all.
    #[test]
    fn slip_stops_at_material_bounds_and_cancel_writes_nothing() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let id = rt.state.song.doc().tracks()[0].clips()[0].id();
        let full = rt.state.song.doc().tracks()[0].clips()[0].length().get();
        rt.state
            .song
            .ctl
            .trim_clip(id, rizz_core::edit::TrimEdge::End, -full / 2)?;
        // Programmatic edits bypass the runtime's invalidation: without this
        // the layout lags a frame behind the document.
        rt.invalidate();
        rt.frame(0.016);
        let clip = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let media = rt.state.song.doc().media()[&clip.media()].clone();
        let frames = media.length_frames() as i64;
        let element = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(format!("clip-{id}").as_str()) && !e.exiting)
            .expect("fixture clip is mounted");
        let x = element.rect[0] + element.rect[2] * 0.5;
        let y = element.rect[1] + element.rect[3] * 0.5;

        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::ALT));
        // A huge leftward travel clamps at the end of the material: the
        // window never extends past the last frame.
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x - 4000., y);
        rt.frame(0.016);
        rt.pointer_up(x - 4000., y);
        rt.frame(0.016);
        let doc = rt.state.song.doc().clone();
        let slipped = doc.tracks()[0].clips()[0].clone();
        let map = rizz_core::ConstantTempoMap::new(doc.tempo(), media.native_rate())?;
        let length_frames = rizz_core::TimeMap::ticks_to_samples(&map, slipped.length()).get();
        assert!(
            slipped.source_offset().get() >= 0
                && slipped.source_offset().get() + length_frames <= frames,
            "the window stays inside the material: offset {} len {} of {}",
            slipped.source_offset().get(),
            length_frames,
            frames
        );
        assert!(
            slipped.source_offset().get() > 0,
            "the clamped slip still moved into the material"
        );

        // A huge rightward travel back clamps at the first frame — the
        // offset never goes negative.
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x + 4000., y);
        rt.frame(0.016);
        rt.pointer_up(x + 4000., y);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0]
                .source_offset()
                .get(),
            0,
            "slipping back stops exactly at the first frame"
        );

        // Cancel mid-travel: the document and the history gain nothing.
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x - 64., y);
        rt.frame(0.016);
        assert!(rt.state.edit.slip_drag.is_some());
        rt.cancel_pointer();
        rt.frame(0.016);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::NONE));
        assert!(
            rt.state.edit.slip_drag.is_none(),
            "cancel drops the gesture"
        );
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0]
                .source_offset()
                .get(),
            0,
            "cancel never writes the document"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before,
            "a cancelled slip never reaches the undo history"
        );
        Ok(())
    }

    /// The zoomed waveform oracle: the rendering follows the slipped window,
    /// and after one undo the zoomed waveform is exactly the original again.
    #[test]
    fn zoomed_waveform_matches_original_after_slip_undo() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let id = rt.state.song.doc().tracks()[0].clips()[0].id();
        let full = rt.state.song.doc().tracks()[0].clips()[0].length().get();
        rt.state
            .song
            .ctl
            .trim_clip(id, rizz_core::edit::TrimEdge::End, -full / 2)?;
        // Programmatic edits bypass the runtime's invalidation: without this
        // the layout lags a frame behind the document.
        rt.invalidate();
        rt.frame(0.016);
        let clip = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let zoomed = Plot {
            note_alpha_floor: 0.6,
            width: 400.,
            height: 60.,
            ppt: 0.5,
            offset: 0.,
            device_scale: 1.,
            fg: rune::Color::srgb(0x8099b3),
        };
        let before = marks(&rt.state.song, &clip, Shape::new(), zoomed, false);
        assert!(
            !before.is_empty(),
            "the fixture clip renders waveform content when zoomed"
        );

        let element = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(format!("clip-{id}").as_str()) && !e.exiting)
            .expect("fixture clip is mounted");
        let x = element.rect[0] + element.rect[2] * 0.5;
        let y = element.rect[1] + element.rect[3] * 0.5;
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::ALT));
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x - 64., y);
        rt.frame(0.016);
        rt.pointer_up(x - 64., y);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::NONE));
        rt.frame(0.016);

        let slipped = rt.state.song.doc().tracks()[0].clips()[0].clone();
        assert!(
            slipped.source_offset() > clip.source_offset(),
            "the slip committed"
        );
        let during = marks(&rt.state.song, &slipped, Shape::new(), zoomed, false);
        assert_ne!(
            during, before,
            "the zoomed waveform follows the slipped window"
        );
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        let reverted = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let restored = marks(&rt.state.song, &reverted, Shape::new(), zoomed, false);
        assert_eq!(
            restored, before,
            "after one undo the zoomed waveform is exactly the original"
        );
        Ok(())
    }

    // Carbon break's second clip shifted left so it overlaps the first clip's
    // tail by 1920 ticks — an isolated partial overlap, the only geometry a
    // crossfade can ever attach to.
    fn arrangement_overlap_runtime(
        configure: impl FnOnce(&mut serde_json::Value),
    ) -> anyhow::Result<Runtime<Studio>> {
        let dir = std::env::temp_dir().join(format!("xfade-art-{}", rizz_core::ClipId::new()));
        std::fs::create_dir(&dir)?;
        let mut file: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../examples/afterglow/Afterglow.rizz.json"
        ))?;
        file["project"]["tracks"][0]["clips"][1]["start_ticks"] = serde_json::json!(5760);
        configure(&mut file);
        let path = dir.join("test.rizz.json");
        std::fs::write(&path, serde_json::to_vec(&file)?)?;
        for (wav, bytes) in [
            (
                "break.wav",
                &include_bytes!("../../../../examples/afterglow/break.wav")[..],
            ),
            (
                "sub.wav",
                &include_bytes!("../../../../examples/afterglow/sub.wav")[..],
            ),
            (
                "chords.wav",
                &include_bytes!("../../../../examples/afterglow/chords.wav")[..],
            ),
            (
                "glass.wav",
                &include_bytes!("../../../../examples/afterglow/glass.wav")[..],
            ),
        ] {
            std::fs::write(dir.join(wav), bytes)?;
        }
        let song = Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                el().size(1100., 620.)
                    .child(p.arrangement(s, 1000., 620.).absolute(0., 0.))
            },
            (1100., 620.),
            Env::new(true, 1.),
        ))
    }

    fn overlap_clip_center(rt: &Runtime<Studio>, index: usize) -> (f32, f32) {
        let id = rt.state.song.doc().tracks()[0].clips()[index].id();
        let key = format!("clip-{id}");
        let element = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key.as_str()))
            .expect("overlap fixture clip is visible");
        (
            element.rect[0] + element.rect[2] * 0.5,
            element.rect[1] + element.rect[3] * 0.5,
        )
    }

    #[test]
    fn overlap_zone_and_menu_expose_length_and_pair_state() -> anyhow::Result<()> {
        let mut rt = arrangement_overlap_runtime(|_| {})?;
        rt.frame(0.);
        let clips = rt.state.song.doc().tracks()[0].clips();
        let (a, b) = (clips[0].id(), clips[1].id());
        let (overlap_key, xfade_key) = (format!("clip-overlap-{b}"), format!("clip-xfade-{b}"));
        assert!(
            rt.find(&overlap_key).is_some(),
            "an unpaired isolated overlap marks its zone"
        );
        assert!(
            rt.find(&xfade_key).is_none(),
            "no crossfade marker before pairing"
        );
        let (x, y) = overlap_clip_center(&rt, 1);
        right_click(&mut rt, x, y);
        let item = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-clip-crossfade"))
            .expect("clip menu carries the overlap crossfade entry");
        let label = item.label.clone().unwrap_or_default();
        assert!(
            label.contains("Crossfade overlap"),
            "unpaired state is named honestly: {label}"
        );
        assert!(
            label.contains("1920"),
            "the entry exposes the overlap length in ticks: {label}"
        );
        assert!(!item.disabled, "the pair can be created here");
        rt.click("ctx-clip-crossfade");
        rt.frame(0.016);
        rt.frame(0.016);
        let json = rt.state.song.doc().tracks()[0]
            .clip(b)
            .expect("clip b")
            .passthrough()
            .as_json()
            .unwrap_or("")
            .to_owned();
        assert!(
            json.contains(&a.to_string()),
            "the incoming clip now points at the outgoing clip: {json}"
        );
        assert!(
            rt.find(&xfade_key).is_some(),
            "the paired overlap is marked as a crossfade"
        );
        assert!(
            rt.find(&overlap_key).is_none(),
            "the unpaired marking is gone once paired"
        );
        let (x, y) = overlap_clip_center(&rt, 1);
        right_click(&mut rt, x, y);
        let item = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-clip-crossfade"))
            .expect("crossfade entry still present");
        let label = item.label.clone().unwrap_or_default();
        assert!(
            label.contains("Remove crossfade") && label.contains("1920"),
            "the paired state and length are exposed: {label}"
        );
        assert!(
            rt.state.song.ctl.undo()?,
            "exactly one undo reverses the pair"
        );
        rt.invalidate();
        rt.frame(0.016);
        assert!(
            rt.find(&overlap_key).is_some(),
            "undo returns the zone to its unpaired marking"
        );
        assert!(
            !rt.state.song.ctl.undo_stack().can_undo(),
            "the pair toggle is a single undo step"
        );
        Ok(())
    }

    #[test]
    fn locked_overlap_clip_is_never_rewritten_by_the_menu_action() -> anyhow::Result<()> {
        let mut rt = arrangement_overlap_runtime(|file| {
            file["project"]["tracks"][0]["clips"][1]["locked"] = serde_json::json!(true);
        })?;
        rt.frame(0.);
        let b = rt.state.song.doc().tracks()[0].clips()[1].id();
        let original = rt.state.song.doc().tracks()[0]
            .clip(b)
            .expect("clip b")
            .passthrough()
            .clone();
        let (x, y) = overlap_clip_center(&rt, 1);
        right_click(&mut rt, x, y);
        assert!(
            rt.find("ctx-clip-crossfade").is_some(),
            "the overlap entry is visible even when the pair is protected"
        );
        rt.click("ctx-clip-crossfade");
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().tracks()[0]
                .clip(b)
                .expect("clip b")
                .passthrough(),
            &original,
            "a locked clip's metadata is byte-identical after the refused action"
        );
        assert!(
            !rt.state.song.ctl.undo_stack().can_undo(),
            "the refusal commits nothing"
        );
        assert!(
            !rt.state.notice.is_empty(),
            "the refusal is explained to the user"
        );
        assert!(
            rt.find(&format!("clip-xfade-{b}")).is_none(),
            "no crossfade is ever drawn on a protected pair"
        );
        Ok(())
    }

    #[test]
    fn clip_context_menu_dismisses_on_window_blur_without_side_effects() -> anyhow::Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            crate::view,
            (1280., 720.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let (_, x, y) = first_clip_center(&rt);
        right_click(&mut rt, x, y);
        assert!(rt.find("ctx-menu-popup").is_some());
        let before = rt.state.song.doc().clone();
        let revision = rt.state.song.ctl.document_revision();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let focus = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .filter(|e| e.focused && !e.exiting)
                .filter_map(|e| e.key)
                .collect::<Vec<_>>()
        };
        assert!(focus(&rt).iter().any(|k| k.starts_with("ctx-clip-")));
        rt.window_focus(false);
        rt.frame(0.016);
        assert!(!rt.state.edit.context.is_open());
        assert!(rt.find("ctx-menu-popup").is_none());
        assert_eq!(focus(&rt), ["arrangement"]);
        rt.window_focus(true);
        rt.frame(0.016);
        context_key(&mut rt, Key::Enter);
        context_key(&mut rt, Key::Text(" ".into()));
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn split_read_names_a_repeat_after_slip_and_rejects_the_old_repair() -> anyhow::Result<()> {
        use rizz_core::edit::TrimEdge;
        let mut rt = inspector_runtime()?;
        rt.state.select_clip(0, 0);
        let clip = rt.state.selected().unwrap().id();
        rt.state.song.ctl.trim_clip(clip, TrimEdge::End, -7663)?;
        rt.state.song.ctl.slip_clip(clip, 7663)?;
        rt.state.song.ctl.move_clip(clip, 17)?;
        rt.state.position = 19;
        rt.frame(0.016);
        let preview = SplitRead::capture(&rt.state).unwrap();
        // 191575 native frames -> 176010, 191625 -> 176055. The timeline
        // spans 46 frames, so a split repeats frame 176055 at 44.1 kHz.
        assert!(preview.label().contains("aligned · 48000 Hz"));
        assert!(preview.label().contains("44100 Hz · repeat 1f"));
        assert_eq!(preview.common.unwrap().tick, 18);
        rt.state.song.ctl.slip_clip(clip, -1)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|s, tx| {
            arrangement_execute(
                s,
                tx,
                "ctx-clip-split-common",
                &ctxmenu::Target::Clip(Some(preview.clone())),
            )
        });
        assert!(rt.state.notice.contains("reopen"));
        assert_eq!(depth, rt.state.song.ctl.undo_stack().undo_len());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn split_read_offers_a_common_cut_when_only_the_active_rate_aligns() -> anyhow::Result<()> {
        use rizz_core::edit::TrimEdge;
        let mut rt = inspector_runtime()?;
        rt.state.select_clip(0, 0);
        let clip = rt.state.selected().unwrap().id();
        assert_eq!(rt.state.song.ctl.render_rate(), 48_000);
        rt.state.song.ctl.trim_clip(clip, TrimEdge::End, -7663)?;
        rt.state.song.ctl.move_clip(clip, 16)?;
        rt.state.position = 17;
        rt.frame(0.016);
        // 48 kHz is exact. At 44.1 kHz [16,17) spans 22 frames but the
        // 25-frame native shift rounds to 23. Tick 33 would be a match,
        // but it is still the exclusive end of this shortened clip.
        let short = SplitRead::capture(&rt.state).unwrap();
        assert!(short.label().contains("No common cut"));
        assert!(short.label().contains("44100 Hz · skip 1f"));
        assert!(short.common.is_none());
        rt.state.song.ctl.trim_clip(clip, TrimEdge::End, 1)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let p = SplitRead::capture(&rt.state).unwrap();
        assert_eq!(p.aligned, [None; 2]);
        assert_eq!(p.common.unwrap().tick, 33);
        rt.update(|s, tx| {
            arrangement_execute(
                s,
                tx,
                "ctx-clip-split-common",
                &ctxmenu::Target::Clip(Some(p.clone())),
            )
        });
        let right = rt.state.selected().unwrap();
        assert_eq!(
            (right.start().get(), right.source_offset().get()),
            (33, 425)
        );
        assert_eq!(rt.state.position, 17);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn split_read_offers_both_safe_sides_and_commits_the_later_tie() -> anyhow::Result<()> {
        use rizz_core::edit::TrimEdge;
        let mut rt = inspector_runtime()?;
        rt.state.select_clip(0, 0);
        let source = rt.state.selected().unwrap().clone();
        let id = source.id();
        rt.state.song.ctl.trim_clip(id, TrimEdge::End, -7640)?;
        rt.state.song.ctl.move_clip(id, 3)?;
        rt.state
            .song
            .ctl
            .set_fade(id, 13, 23, source.fade_shape())?;
        rt.state.position = 18;
        // At 44.1 kHz the cut at 18 and its two neighbors skip one
        // frame. The only two intact shared cuts are exactly at the two
        // written fade boundaries; at the active 48 kHz any cut aligns.
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let p = SplitRead::capture(&rt.state).unwrap();
        assert_eq!(p.common.unwrap().tick, 16);
        assert_eq!(p.opposite.unwrap().tick, 20);
        assert_eq!(
            p.choices().iter().filter(|(_, cut)| cut.is_some()).count(),
            2
        );
        rt.update(|s, tx| {
            arrangement_execute(
                s,
                tx,
                "ctx-clip-split-opposite",
                &ctxmenu::Target::Clip(Some(p.clone())),
            )
        });
        let clips = rt.state.song.doc().tracks()[0].clips();
        assert_eq!(clips[0].end().get(), 20);
        assert_eq!(clips[1].start().get(), 20);
        assert_eq!(clips[1].fade_out().get(), 23);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.state.select_clip(0, 0);
        rt.state.position = 18;
        rt.state
            .song
            .ctl
            .set_fade(id, 13, 24, source.fade_shape())?;
        let single = SplitRead::capture(&rt.state).unwrap();
        assert_eq!(single.common.unwrap().tick, 16);
        assert_eq!(single.opposite, None);
        Ok(())
    }

    #[test]
    fn split_read_names_one_lost_release_frame_only_at_44100() -> anyhow::Result<()> {
        use rizz_core::edit::TrimEdge;
        let mut rt = inspector_runtime()?;
        rt.state.select_clip(0, 0);
        let source = rt.state.selected().unwrap().clone();
        let id = source.id();
        rt.state.song.ctl.trim_clip(id, TrimEdge::End, -7616)?;
        rt.state.song.ctl.slip_clip(id, 7616)?;
        rt.state.song.ctl.trim_clip(id, TrimEdge::End, 1)?;
        rt.state.song.ctl.set_fade(id, 0, 48, source.fade_shape())?;
        rt.state.position = 16;
        let preview = SplitRead::capture(&rt.state).unwrap();
        assert!(preview.common_here && preview.shortens);
        assert_eq!(preview.right_out, 1200);
        assert_eq!(preview.conflict, None);
        assert!(preview.label().contains("44100 Hz · fade-out loses 1f"));
        assert_eq!(preview.common.unwrap().tick, 15);
        rt.state.position = 15;
        let repaired = SplitRead::capture(&rt.state).unwrap();
        assert_eq!(repaired.release_loss, None);
        assert!(repaired.common_here && !repaired.shortens);
        Ok(())
    }

    #[test]
    fn split_read_finds_the_last_full_fade_even_from_silence() -> anyhow::Result<()> {
        use rizz_core::edit::TrimEdge;
        let mut rt = inspector_runtime()?;
        rt.state.select_clip(0, 0);
        let source = rt.state.selected().unwrap().clone();
        let id = source.id();
        // Leave 7552 ticks of media under a 7680-tick clip without
        // overlapping the next clip. The slip is exactly 2940 frames at
        // 44.1 kHz too, so tick 7312 preserves the fade at every rate.
        rt.state.song.ctl.trim_clip(id, TrimEdge::End, -128)?;
        rt.state.song.ctl.slip_clip(id, 128)?;
        rt.state.song.ctl.trim_clip(id, TrimEdge::End, 128)?;
        rt.state
            .song
            .ctl
            .set_fade(id, 0, 240, source.fade_shape())?;
        let doc = rt.state.song.doc().clone();
        for (at, retained) in [(7440, 2800), (7600, 0)] {
            rt.state.position = at;
            let p = SplitRead::capture(&rt.state).unwrap();
            assert_eq!(p.right_out, retained);
            assert!(p.shortens && p.label().contains("Shortens a fade"));
            assert_eq!(p.label().contains("silence at cut"), retained == 0);
            let safe = p.common.unwrap();
            assert_eq!(
                (safe.tick, safe.fade_out, safe.shortens),
                (7312, 6000, false)
            );
            assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn split_read_preserves_written_fades_on_explicit_common_cut() -> anyhow::Result<()> {
        let mut rt = inspector_runtime()?;
        rt.state.select_clip(0, 0);
        rt.frame(0.);
        let source = rt.state.selected().unwrap().clone();
        let id = source.id();
        rt.state
            .song
            .ctl
            .set_fade(id, 960, 240, source.fade_shape())?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        for (at, expected) in [(480, 960), (7560, 7440)] {
            rt.state.select_clip(0, 0);
            rt.state.position = at;
            let p = SplitRead::capture(&rt.state).unwrap();
            assert!(p.common_here && p.label().contains("Shortens a fade"));
            let safe = p.common.unwrap();
            assert_eq!(
                (safe.tick, safe.fade_in, safe.fade_out),
                (expected, 24000, 6000)
            );
            assert!(!safe.shortens);
            rt.update(|s, tx| {
                arrangement_execute(
                    s,
                    tx,
                    "ctx-clip-split-common",
                    &ctxmenu::Target::Clip(Some(p.clone())),
                )
            });
            let right = rt.state.selected().unwrap();
            let left = rt.state.song.doc().tracks()[0].clip(id).unwrap();
            assert_eq!(
                (
                    right.start().get(),
                    left.fade_in().get(),
                    right.fade_out().get()
                ),
                (expected, 960, 240)
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            assert!(rt.state.song.ctl.undo()?);
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn split_read_keeps_native_offset_and_refuses_an_undone_edit() -> anyhow::Result<()> {
        let mut rt = inspector_runtime()?;
        rt.state.select_clip(0, 0);
        rt.frame(0.);
        let source = rt.state.song.doc().tracks()[0].clips()[0].clone();
        let clip = source.id();
        rt.state
            .song
            .ctl
            .set_fade(clip, 960, 240, source.fade_shape())?;
        rt.state.position = source.start().get() + 480;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let p = SplitRead::capture(&rt.state).expect("eligible cut");
        assert_eq!(p.clip, clip);
        assert_eq!(p.windows.unwrap()[0].played, 12000);
        assert!(p.label().contains("aligned"));
        assert!(p.label().contains("44.1 / 48 / 96 kHz aligned"));
        assert_eq!(p.aligned, [None; 2]);
        rt.update(|s, tx| {
            arrangement_execute(
                s,
                tx,
                "ctx-clip-split-after",
                &ctxmenu::Target::Clip(Some(p.clone())),
            )
        });
        assert!(rt.state.notice.contains("No aligned split"));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert_eq!((p.left_in, p.right_out), (12000, 6000));
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.state.position += 1;
        assert!(!p.current(&rt.state));
        rt.state.position -= 1;
        rt.state.song.ctl.set_loop(Some((0, 960)), true)?;
        assert!(rt.state.song.ctl.undo()?);
        rt.update(|s, tx| {
            arrangement_execute(
                s,
                tx,
                "ctx-clip-split",
                &ctxmenu::Target::Clip(Some(p.clone())),
            )
        });
        assert!(rt.state.notice.contains("reopen"));
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        let fresh = SplitRead::capture(&rt.state).unwrap();
        rt.update(|s, tx| {
            arrangement_execute(
                s,
                tx,
                "ctx-clip-split",
                &ctxmenu::Target::Clip(Some(fresh.clone())),
            )
        });
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let right = rt.state.selected().unwrap();
        assert_ne!(right.id(), clip);
        assert_eq!(right.source_offset().get(), p.right_offset);
        assert_eq!((right.fade_in().get(), right.fade_out().get()), (0, 240));
        let left = rt.state.song.doc().tracks()[0].clip(clip).unwrap();
        assert_eq!((left.fade_in().get(), left.fade_out().get()), (480, 0));
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn clip_context_menu_opens_executes_duplicate_and_closes() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let (_, x, y) = first_clip_center(&rt);
        let clips = rt.state.song.doc().tracks()[rt.state.track].clips().len();
        right_click(&mut rt, x, y);
        assert!(rt.find("ctx-menu-popup").is_some(), "clip menu opens");
        for key in [
            "ctx-clip-cut",
            "ctx-clip-copy",
            "ctx-clip-duplicate",
            "ctx-clip-delete",
            "ctx-clip-split",
            "ctx-clip-consolidate",
            "ctx-clip-loop",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        let consolidate = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-clip-consolidate"))
            .expect("consolidate item exists");
        assert!(
            consolidate.disabled,
            "consolidate requires a multi-clip selection"
        );
        rt.click("ctx-clip-duplicate");
        rt.frame(0.016);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "activation closes the menu"
        );
        assert_eq!(
            rt.state.song.doc().tracks()[rt.state.track].clips().len(),
            clips + 1,
            "duplicate uses the existing arrangement command"
        );
        let lane = rt.state.song.doc().tracks()[rt.state.track].clone();
        let copy = rt.state.selected().expect("duplicated clip selection");
        assert_eq!(
            (copy.start(), copy.end()),
            (rizz_core::Ticks(15360), rizz_core::Ticks(23040)),
            "pointer duplicate occupies the first free space after the adjacent clip"
        );
        assert!(lane.clip(copy.id()).is_some());
        Ok(())
    }

    #[test]
    fn clip_context_menu_preserves_a_multi_selection_on_member_clips() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let ids = rt.state.song.doc().tracks()[0]
            .clips()
            .iter()
            .take(2)
            .map(|clip| clip.id())
            .collect::<std::collections::BTreeSet<_>>();
        assert!(ids.len() >= 2, "fixture needs two clips on the first track");
        rt.state.edit.group = ids.clone();
        let key = format!("clip-{}", ids.iter().next_back().expect("second clip"));
        let element = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key.as_str()))
            .expect("group member clip is visible");
        right_click(
            &mut rt,
            element.rect[0] + element.rect[2] * 0.5,
            element.rect[1] + element.rect[3] * 0.5,
        );
        assert!(rt.find("ctx-menu-popup").is_some());
        assert_eq!(
            rt.state.edit.group, ids,
            "right-clicking a member keeps the multi-selection intact"
        );
        let consolidate = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-clip-consolidate"))
            .expect("consolidate item exists");
        assert!(
            !consolidate.disabled,
            "multi-selection enables the existing consolidate command"
        );
        Ok(())
    }

    #[test]
    fn clip_context_menu_keyboard_wraps_and_enter_executes() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let (_, x, y) = first_clip_center(&rt);
        let clips = rt.state.song.doc().tracks()[rt.state.track].clips().len();
        right_click(&mut rt, x, y);
        assert!(rt.find("ctx-menu-popup").is_some());
        // The first enabled row is focused on open. Up wraps to the final trim
        // row; Down then steps forward through the wrap rather than stopping.
        context_key(&mut rt, Key::Up);
        context_key(&mut rt, Key::Down);
        assert!(
            rt.elements()
                .into_iter()
                .any(|element| element.key.as_deref() == Some("ctx-clip-cut") && element.focused),
            "wrapping keeps focus on a real menu item"
        );
        // Cut -> Copy -> Duplicate.
        context_key(&mut rt, Key::Down);
        context_key(&mut rt, Key::Down);
        context_key(&mut rt, Key::Enter);
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());
        assert_eq!(
            rt.state.song.doc().tracks()[rt.state.track].clips().len(),
            clips + 1,
            "Enter activates Duplicate"
        );
        Ok(())
    }

    #[test]
    fn clip_context_menu_escape_light_dismiss_and_right_drag_contract() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let (_, x, y) = first_clip_center(&rt);
        right_click(&mut rt, x, y);
        assert!(rt.find("ctx-menu-popup").is_some());
        context_key(&mut rt, Key::Escape);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "Escape closes the menu"
        );

        right_click(&mut rt, x, y);
        assert!(rt.find("ctx-menu-popup").is_some());
        rt.pointer_down(960., 590.);
        rt.pointer_up(960., 590.);
        rt.frame(0.016);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "an outside primary press light-dismisses the menu"
        );

        rt.secondary_down(x, y);
        rt.pointer_move(x + 18., y + 2.);
        rt.secondary_up(x + 18., y + 2.);
        rt.frame(0.016);
        assert!(
            rt.find("ctx-menu-popup").is_none(),
            "right-drag past the click slop suppresses the context menu"
        );

        // Edge grips are primary-button trim controls only. A secondary press
        // at the same few points still belongs to the clip's context menu,
        // while secondary travel suppresses it without starting a trim edit.
        let (key, _, _) = first_clip_center(&rt);
        let clip_rect = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key.as_str()))
            .expect("clip element")
            .rect;
        let edge_x = clip_rect[0] + 2.;
        let edge_y = clip_rect[1] + clip_rect[3] * 0.5;
        right_click(&mut rt, edge_x, edge_y);
        assert!(
            rt.find("ctx-menu-popup").is_some(),
            "secondary-clicking a trim grip opens the owning clip menu"
        );
        context_key(&mut rt, Key::Escape);
        let start = rt.state.song.doc().tracks()[0].clips()[0].start();
        rt.secondary_down(edge_x, edge_y);
        rt.pointer_move(edge_x + 24., edge_y);
        rt.secondary_up(edge_x + 24., edge_y);
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());
        assert!(rt.state.edit.trim_drag.is_none());
        assert_eq!(
            rt.state.song.doc().tracks()[0].clips()[0].start(),
            start,
            "secondary edge drags never trim"
        );
        Ok(())
    }

    #[test]
    fn track_context_menu_toggles_existing_track_state() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        // The first lane header occupies the arrangement sidebar beneath the ruler.
        right_click(&mut rt, 70., 58.);
        assert!(rt.find("ctx-menu-popup").is_some(), "track menu opens");
        for key in [
            "ctx-track-mute",
            "ctx-track-solo",
            "ctx-track-freeze",
            "ctx-track-bounce",
            "ctx-track-print",
            "ctx-track-lock",
            "ctx-track-properties",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        for key in ["ctx-track-mute", "ctx-track-solo", "ctx-track-lock"] {
            let element = rt
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .expect("track check item exists");
            assert_eq!(element.role, "menuitemcheckbox");
        }
        let muted = rt.state.song.doc().tracks()[rt.state.track].mute();
        rt.click("ctx-track-mute");
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());
        assert_eq!(
            rt.state.song.doc().tracks()[rt.state.track].mute(),
            !muted,
            "Mute executes the existing track command"
        );
        right_click(&mut rt, 70., 58.);
        rt.click("ctx-track-properties");
        rt.frame(0.016);
        assert!(
            matches!(rt.state.page, crate::Page::Tracks),
            "the rename item opens the existing track-management surface"
        );
        Ok(())
    }

    #[test]
    fn empty_arrangement_paste_uses_the_clicked_tick() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let (_, clip_x, clip_y) = first_clip_center(&rt);
        right_click(&mut rt, clip_x, clip_y);
        rt.click("ctx-clip-copy");
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());

        // Move the arrangement window beyond the fixture content so the click
        // is empty timeline on an existing lane rather than unused space.
        rt.state.left = 100_000.;
        rt.invalidate();
        rt.frame(0.016);
        let x = 500.;
        let y = 58.;
        right_click(&mut rt, x, y);
        assert!(rt.find("ctx-menu-popup").is_some());
        let paste = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-empty-paste"))
            .expect("paste item exists");
        assert!(!paste.disabled, "copying a clip enables paste-at-position");
        let (left, ppt, _) = rt.state.viewport.get();
        let sidebar = Palette::new(rt.state.style, 1100., 620., 1.).sidebar();
        let expected = (left + (x - sidebar) / ppt).round().max(0.) as i64;
        rt.click("ctx-empty-paste");
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());
        let pasted = rt.state.selected().expect("paste selects the new clip");
        assert_eq!(pasted.start().get(), expected);
        Ok(())
    }

    #[test]
    fn arrangement_context_menu_flips_and_clamps_inside_the_surface() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        // Bottom-right unused timeline space is the worst-case anchor: the menu
        // must flip up/left rather than escape the clipped arrangement surface.
        right_click(&mut rt, 970., 590.);
        assert!(rt.find("ctx-menu-popup").is_some());
        let arrangement = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("arrangement"))
            .expect("arrangement element exists");
        let popup = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-menu-popup"))
            .expect("context popup exists");
        assert!(
            popup.target[0] >= arrangement.rect[0] - 0.5
                && popup.target[1] >= arrangement.rect[1] - 0.5
                && popup.target[0] + popup.target[2]
                    <= arrangement.rect[0] + arrangement.rect[2] + 0.5
                && popup.target[1] + popup.target[3]
                    <= arrangement.rect[1] + arrangement.rect[3] + 0.5,
            "popup target {:?} must stay inside arrangement {:?}",
            popup.target,
            arrangement.rect
        );
        Ok(())
    }

    #[test]
    fn empty_arrangement_menu_marks_unavailable_paste_disabled() -> anyhow::Result<()> {
        let mut rt = arrangement_drag_runtime()?;
        rt.frame(0.);
        let arrangement = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("arrangement"))
            .expect("arrangement element exists");
        assert!(
            arrangement.rect[2] > 0. && arrangement.rect[3] > 0.,
            "the arrangement surface itself participates in hit-testing: {:?}",
            arrangement.rect
        );
        // Far below the four-track fixture is unused arrangement space.
        right_click(&mut rt, 520., 500.);
        assert!(rt.find("ctx-menu-popup").is_some(), "empty-area menu opens");
        let paste = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("ctx-empty-paste"))
            .expect("empty-area menu has paste");
        assert!(paste.disabled, "empty clipboard disables paste-at-position");
        assert!(rt.find("ctx-empty-insert-track").is_some());
        rt.click("ctx-empty-paste");
        rt.frame(0.016);
        assert!(
            rt.find("ctx-menu-popup").is_some(),
            "disabled items are visible but do not activate or close the menu"
        );
        context_key(&mut rt, Key::Escape);
        assert!(rt.find("ctx-menu-popup").is_none());

        let tracks = rt.state.song.doc().tracks().len();
        right_click(&mut rt, 520., 500.);
        rt.click("ctx-empty-insert-track");
        rt.frame(0.016);
        assert!(rt.find("ctx-menu-popup").is_none());
        assert_eq!(
            rt.state.song.doc().tracks().len(),
            tracks + 1,
            "Insert track executes the existing track command"
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    fn afterglow_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow")
    }

    #[cfg(feature = "workspace-experimental")]
    thread_local! {
        static DROP_TEST_SOURCE: std::cell::RefCell<Option<Box<dyn Fn() -> El>>> =
            std::cell::RefCell::new(None);
    }

    #[cfg(feature = "workspace-experimental")]
    fn drop_test_view(s: &Studio, _: &mut Cx<Studio>) -> El {
        let p = Palette::new(s.style, 1100., 620., 1.);
        DROP_TEST_SOURCE.with(|slot| {
            let source = slot.borrow();
            let source = source.as_ref().expect("drop test source installed");
            el().size(1100., 620.)
                .child(p.arrangement(s, 1000., 620.).absolute(0., 0.))
                .child(source())
        })
    }

    #[cfg(feature = "workspace-experimental")]
    fn drop_runtime(
        project: &Path,
        source: impl Fn() -> El + 'static,
    ) -> anyhow::Result<Runtime<Studio>> {
        let song = Score::load(project, true)?;
        DROP_TEST_SOURCE.with(|slot| *slot.borrow_mut() = Some(Box::new(source)));
        Ok(Runtime::new(
            Studio::new(song),
            drop_test_view,
            (1100., 620.),
            Env::new(true, 1.),
        ))
    }

    #[cfg(feature = "workspace-experimental")]
    fn file_drag_source(path: PathBuf) -> impl Fn() -> El + 'static {
        move || {
            el().key("test-drop-source")
                .absolute(1050., 10.)
                .size(30., 30.)
                .drag_payload(super::super::browser::BrowserFileDrag {
                    path: path.clone(),
                    project: None,
                })
        }
    }

    #[cfg(feature = "workspace-experimental")]
    fn begin_payload_drag(rt: &mut Runtime<Studio>) {
        rt.pointer_down(1065., 25.);
        rt.pointer_move(1025., 25.);
        assert!(
            rt.is_app_dragging(),
            "test payload source crosses the drag threshold"
        );
    }

    #[cfg(feature = "workspace-experimental")]
    fn element_text(rt: &Runtime<Studio>, key: &str) -> Option<String> {
        rt.elements()
            .into_iter()
            .find(|element| !element.exiting && element.key.as_deref() == Some(key))
            .and_then(|element| element.text)
    }

    #[cfg(feature = "workspace-experimental")]
    fn drain_drop_import(rt: &mut Runtime<Studio>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while rt.state.song.ctl.browser_import_active() {
            assert!(std::time::Instant::now() < deadline, "{}", rt.state.notice);
            rt.update(|s, tx| {
                super::super::browser::poll(s, tx);
            });
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        rt.frame(1.0 / 60.0);
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn drop_overlay_names_real_payload_and_targets_only_during_a_browser_drag() -> anyhow::Result<()>
    {
        let project = afterglow_dir().join("Afterglow.rizz.json");
        let wav = afterglow_dir().join("break.wav");
        let mut rt = drop_runtime(&project, file_drag_source(wav))?;
        rt.frame(0.0);
        let doc = rt.state.song.doc().clone();
        assert!(
            rt.find("wui-drop-arrange-outer").is_none(),
            "no drop billboard is mounted while no drag is active"
        );
        assert!(rt.state.edit.file_drop_overlay.is_none());

        begin_payload_drag(&mut rt);
        rt.pointer_move(300., 140.);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state
                .edit
                .file_drop_overlay
                .as_ref()
                .is_some_and(|model| model.active)
        );
        assert_eq!(
            element_text(&rt, "wui-drop-arrange-payload").as_deref(),
            Some("Audio file · break.wav")
        );
        assert!(rt.find("wui-drop-arrange-target-lane-1").is_some());
        let label =
            element_text(&rt, "wui-drop-arrange-target-label-0").expect("overlay target row text");
        assert!(label.contains("Track 02"), "{label}");
        assert!(label.contains("Soft sub"), "{label}");
        assert!(label.contains("release to drop"), "{label}");

        rt.pointer_move(300., 440.);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("wui-drop-arrange-target-new-track").is_some());
        let label =
            element_text(&rt, "wui-drop-arrange-target-label-0").expect("new-track target text");
        assert!(label.contains("New track"), "{label}");
        assert!(label.contains("release to drop"), "{label}");

        rt.pointer_move(1050., 300.);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.edit.file_drop, None);
        assert!(rt.state.edit.file_drop_overlay.is_none());
        assert!(rt.find("wui-drop-arrange-outer").is_none());
        rt.cancel_pointer();
        rt.frame(1.0 / 60.0);
        assert!(!rt.is_app_dragging());
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn forge_preset_over_blank_is_an_honest_refusal_and_leaves_project_unchanged()
    -> anyhow::Result<()> {
        let project = afterglow_dir().join("Afterglow.rizz.json");
        let preset = rizz_dsp::forge::presets::ALL[0].name;
        let mut rt = drop_runtime(&project, move || {
            el().key("test-drop-source")
                .absolute(1050., 10.)
                .size(30., 30.)
                .drag_payload(super::super::browser::BrowserForgeDrag { preset })
        })?;
        rt.frame(0.0);
        let doc = rt.state.song.doc().clone();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        let tracks = rt.state.song.doc().tracks().len();
        let media = rt.state.song.doc().media().len();

        begin_payload_drag(&mut rt);
        rt.pointer_move(300., 440.);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.edit.file_drop, None,
            "an invalid Forge target never borrows the lane highlight"
        );
        assert!(rt.find("file-drop-lane").is_none());
        assert!(rt.find("wui-drop-arrange-target-no-lane").is_some());
        let expected = format!("Forge preset · {preset}");
        assert_eq!(
            element_text(&rt, "wui-drop-arrange-payload").as_deref(),
            Some(expected.as_str())
        );
        let label = element_text(&rt, "wui-drop-arrange-target-label-0").expect("refusal text");
        assert!(label.contains("No track lane"), "{label}");
        assert!(label.contains("cannot accept"), "{label}");

        rt.pointer_up(300., 440.);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.notice, "Drop the preset on an existing track");
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        assert_eq!(rt.state.song.doc().tracks().len(), tracks);
        assert_eq!(rt.state.song.doc().media().len(), media);
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(rt.state.edit.file_drop_overlay.is_none());
        assert!(rt.find("wui-drop-arrange-outer").is_none());

        // Hovering a real lane is still accepted and names the real target.
        begin_payload_drag(&mut rt);
        rt.pointer_move(300., 140.);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.edit.file_drop.is_some());
        assert!(rt.find("wui-drop-arrange-target-lane-1").is_some());
        let label = element_text(&rt, "wui-drop-arrange-target-label-0").expect("lane target text");
        assert!(label.contains("apply Forge preset"), "{label}");
        assert!(label.contains("Track 02"), "{label}");
        rt.cancel_pointer();
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.edit.file_drop, None);
        assert!(rt.state.edit.file_drop_overlay.is_none());
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn browser_drop_places_clip_on_lane_undoes_redoes_and_survives_cold_reopen()
    -> anyhow::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("rizzdaw-u09-drop-{}", rizz_core::ProjectId::new()));
        std::fs::create_dir_all(&dir)?;
        for name in [
            "Afterglow.rizz.json",
            "break.wav",
            "sub.wav",
            "chords.wav",
            "glass.wav",
        ] {
            std::fs::copy(afterglow_dir().join(name), dir.join(name))?;
        }
        let project = dir.join("Afterglow.rizz.json");
        let wav = dir.join("break.wav");
        let mut rt = drop_runtime(&project, file_drag_source(wav))?;
        rt.frame(0.0);
        let before_tracks = rt.state.song.doc().tracks().len();
        let before_lane: Vec<_> = rt.state.song.doc().tracks()[1]
            .clips()
            .iter()
            .map(|clip| clip.id())
            .collect();
        let before_clips = rt.state.song.clips;
        let before_media = rt.state.song.doc().media().len();
        let before_undo = rt.state.song.ctl.undo_stack().undo_len();

        begin_payload_drag(&mut rt);
        rt.pointer_move(192., 140.);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.edit.file_drop,
            Some(super::super::edit::FileDropTarget {
                lane: Some(1),
                tick: 0,
                kind: super::super::edit::FileDropKind::Audio,
            }),
            "hover and release share one geometry: lane 1 at bar 1"
        );
        assert!(rt.find("wui-drop-arrange-target-lane-1").is_some());
        let label = element_text(&rt, "wui-drop-arrange-target-label-0").expect("lane target text");
        assert!(label.contains("Track 02"), "{label}");
        assert!(label.contains("bar 1.00"), "{label}");

        rt.pointer_up(192., 140.);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.edit.file_drop_overlay.is_none());
        assert!(rt.state.edit.file_drop.is_none());
        assert!(
            rt.state.song.ctl.browser_import_active(),
            "release starts exactly one browser import: {}",
            rt.state.notice
        );
        drain_drop_import(&mut rt);
        assert!(!rt.state.song.ctl.browser_import_active());

        let doc = rt.state.song.doc().clone();
        assert_eq!(doc.tracks().len(), before_tracks, "lane drop adds no track");
        let added: Vec<_> = doc.tracks()[1]
            .clips()
            .iter()
            .filter(|clip| !before_lane.contains(&clip.id()))
            .collect();
        assert_eq!(
            added.len(),
            1,
            "one drop imports one clip: {}",
            rt.state.notice
        );
        assert_eq!(
            added[0].start().get(),
            0,
            "clip lands at the hovered bar 1 tick 0"
        );
        assert_eq!(rt.state.song.clips, before_clips + 1);
        assert_eq!(doc.media().len(), before_media + 1);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_undo + 1);
        assert!(rt.state.notice.contains("Imported"), "{}", rt.state.notice);

        // A stray release after the drag finished cannot duplicate the import.
        rt.pointer_up(192., 140.);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.song.clips, before_clips + 1);
        assert_eq!(
            rt.state.song.doc().tracks()[1].clips().len(),
            before_lane.len() + 1
        );

        assert!(rt.state.song.ctl.undo()?, "undo the import");
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.song.doc().tracks()[1].clips().len(),
            before_lane.len()
        );
        assert_eq!(rt.state.song.doc().media().len(), before_media);
        assert!(rt.state.song.ctl.redo()?, "redo the import");
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.song.doc().tracks()[1].clips().len(),
            before_lane.len() + 1
        );
        assert_eq!(rt.state.song.doc().media().len(), before_media + 1);

        let saved = dir.join("Drop Reopen.rizz");
        let _ = rt.state.song.ctl.save_as_verified(&saved)?;
        let expected_clips = rt.state.song.clips;
        let expected_media = rt.state.song.doc().media().len();
        drop(rt);
        let reopened = Score::load(&saved, true)?;
        assert_eq!(reopened.clips, expected_clips);
        assert_eq!(reopened.doc().media().len(), expected_media);
        assert_eq!(reopened.doc().tracks().len(), before_tracks);
        assert_eq!(
            reopened.doc().tracks()[1].clips().len(),
            before_lane.len() + 1
        );
        drop(reopened);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn browser_drop_on_empty_arrangement_appends_one_track_at_tick_zero() -> anyhow::Result<()> {
        let project = afterglow_dir().join("Afterglow.rizz.json");
        let wav = afterglow_dir().join("break.wav");
        let mut rt = drop_runtime(&project, file_drag_source(wav))?;
        rt.frame(0.0);
        let before_tracks = rt.state.song.doc().tracks().len();
        let before_clips = rt.state.song.clips;
        let before_media = rt.state.song.doc().media().len();
        let before_undo = rt.state.song.ctl.undo_stack().undo_len();

        begin_payload_drag(&mut rt);
        rt.pointer_move(192., 440.);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.edit.file_drop,
            Some(super::super::edit::FileDropTarget {
                lane: None,
                tick: 0,
                kind: super::super::edit::FileDropKind::Audio,
            }),
            "blank arrangement space targets a new track at bar 1"
        );
        assert!(rt.find("wui-drop-arrange-target-new-track").is_some());
        let label = element_text(&rt, "wui-drop-arrange-target-label-0").expect("new-track text");
        assert!(label.contains("New track"), "{label}");
        assert!(label.contains("bar 1.00"), "{label}");

        rt.pointer_up(192., 440.);
        rt.frame(1.0 / 60.0);
        drain_drop_import(&mut rt);
        let doc = rt.state.song.doc().clone();
        assert_eq!(doc.tracks().len(), before_tracks + 1);
        let added_track = doc.tracks().last().expect("appended track");
        assert_eq!(added_track.clips().len(), 1);
        assert_eq!(added_track.clips()[0].start().get(), 0);
        assert_eq!(rt.state.song.clips, before_clips + 1);
        assert_eq!(rt.state.song.doc().media().len(), before_media + 1);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_undo + 1);
        assert!(
            rt.state.notice.contains("on a new track"),
            "{}",
            rt.state.notice
        );

        assert!(
            rt.state.song.ctl.undo()?,
            "one undo removes the track and clip"
        );
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.song.doc().tracks().len(), before_tracks);
        assert!(rt.state.song.ctl.redo()?, "redo restores the placement");
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.song.doc().tracks().len(), before_tracks + 1);
        assert_eq!(
            rt.state.song.doc().tracks().last().unwrap().clips()[0]
                .start()
                .get(),
            0
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn browser_drop_escape_cancel_and_unsupported_inputs_leave_project_intact() -> anyhow::Result<()>
    {
        let project = afterglow_dir().join("Afterglow.rizz.json");
        let wav = afterglow_dir().join("break.wav");
        let mut rt = drop_runtime(&project, file_drag_source(wav))?;
        rt.frame(0.0);
        let doc = rt.state.song.doc().clone();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        let tracks = rt.state.song.doc().tracks().len();
        let media = rt.state.song.doc().media().len();
        let clips = rt.state.song.clips;

        // Escape cancels a live payload drag while the target overlay is mounted.
        begin_payload_drag(&mut rt);
        rt.pointer_move(300., 140.);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("wui-drop-arrange-outer").is_some());
        let escape = KeyEvent::from(Key::Escape);
        rt.key(escape.clone());
        rt.key_up(escape);
        rt.frame(1.0 / 60.0);
        assert!(
            !rt.is_app_dragging(),
            "Escape cancels the Rune payload drag"
        );
        assert_eq!(rt.state.edit.file_drop, None);
        assert!(rt.state.edit.file_drop_overlay.is_none());
        assert!(rt.find("wui-drop-arrange-outer").is_none());
        rt.pointer_up(300., 140.);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);

        // Pointer cancellation follows the same cleanup path.
        begin_payload_drag(&mut rt);
        rt.pointer_move(300., 140.);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("wui-drop-arrange-outer").is_some());
        rt.cancel_pointer();
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.edit.file_drop, None);
        assert!(rt.state.edit.file_drop_overlay.is_none());
        assert!(rt.find("wui-drop-arrange-outer").is_none());
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);

        // Leaving the arrangement then releasing outside imports nothing.
        begin_payload_drag(&mut rt);
        rt.pointer_move(300., 140.);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(1050., 300.);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.edit.file_drop_overlay.is_none());
        rt.pointer_up(1050., 300.);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.song.ctl.browser_import_active());
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);

        // A browser-typed payload with an unsupported extension is shown as
        // refusing, and the real import gate rejects it without touching history.
        let unsupported = afterglow_dir().join("notes.txt");
        let mut bad = drop_runtime(&project, file_drag_source(unsupported))?;
        bad.frame(0.0);
        let bad_doc = bad.state.song.doc().clone();
        let bad_undo = bad.state.song.ctl.undo_stack().undo_len();
        begin_payload_drag(&mut bad);
        bad.pointer_move(300., 140.);
        bad.frame(1.0 / 60.0);
        assert_eq!(bad.state.edit.file_drop, None);
        assert!(bad.find("wui-drop-arrange-target-unsupported").is_some());
        let label = element_text(&bad, "wui-drop-arrange-target-label-0").expect("refusal text");
        assert!(label.contains("cannot accept"), "{label}");
        assert!(label.contains("WAV, FLAC or MP3"), "{label}");
        bad.pointer_up(300., 140.);
        bad.frame(1.0 / 60.0);
        assert!(
            bad.state.notice.contains("not a browser audio file"),
            "{}",
            bad.state.notice
        );
        assert!(!bad.state.song.ctl.browser_import_active());
        assert!(bad.state.edit.file_drop_overlay.is_none());
        assert!(std::sync::Arc::ptr_eq(&bad_doc, bad.state.song.doc()));
        assert_eq!(bad.state.song.ctl.undo_stack().undo_len(), bad_undo);
        assert_eq!(bad.state.song.doc().tracks().len(), tracks);
        assert_eq!(bad.state.song.doc().media().len(), media);
        assert_eq!(bad.state.song.clips, clips);

        // An unrelated payload type is not accepted and never mounts feedback.
        struct ForeignPayload;
        let mut foreign = drop_runtime(&project, || {
            el().key("test-drop-source")
                .absolute(1050., 10.)
                .size(30., 30.)
                .drag_payload(ForeignPayload)
        })?;
        foreign.frame(0.0);
        let foreign_doc = foreign.state.song.doc().clone();
        begin_payload_drag(&mut foreign);
        foreign.pointer_move(300., 140.);
        foreign.frame(1.0 / 60.0);
        assert!(foreign.is_app_dragging());
        assert_eq!(foreign.state.edit.file_drop, None);
        assert!(foreign.state.edit.file_drop_overlay.is_none());
        assert!(foreign.find("wui-drop-arrange-outer").is_none());
        foreign.cancel_pointer();
        foreign.frame(1.0 / 60.0);
        assert!(!foreign.is_app_dragging());
        assert!(std::sync::Arc::ptr_eq(
            &foreign_doc,
            foreign.state.song.doc()
        ));
        assert_eq!(foreign.state.song.ctl.undo_stack().undo_len(), undo);
        Ok(())
    }
}
