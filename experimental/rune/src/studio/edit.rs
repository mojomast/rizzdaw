//! Selection and edit dock. Keep the live timeline above the commands.
use super::{Page, Palette, Studio};
use rizz_core::{
    Clip, ConstantTempoMap, FadeShape, PPQ, Samples, Ticks, TimeMap,
    edit::{ClipboardContents, TrimEdge},
};
use rune::{El, Key, KeyEvent, el};
use std::{collections::BTreeSet, sync::Arc};

#[path = "ctxmenu.rs"]
pub(super) mod ctxmenu;

#[derive(Default)]
pub struct State {
    pub(super) tempo_entry: Option<rune::TextEdit>,
    pub group: BTreeSet<rizz_core::ClipId>,
    clipboard: ClipboardContents,
    grid: usize,
    pub ghost: Option<Vec<[f32; 4]>>,
    pub(super) drag: Option<ClipDrag>,
    pub(super) trim_drag: Option<ClipTrim>,
    pub(super) fade_drag: Option<ClipFade>,
    pub(super) slip_drag: Option<ClipSlip>,
    /// Open arrangement/browser context menu, if any.
    pub(super) context: ctxmenu::State,
    pub(super) rename_entry: Option<RenameEntry>,
    pub(super) fade_entry: Option<FadeEntry>,
    /// Arrangement insertion point while a browser file drag is overhead.
    pub file_drop: Option<FileDropTarget>,
    /// Honest target overlay for live in-app browser payload drags (U09).
    #[cfg(feature = "workspace-experimental")]
    pub file_drop_overlay: Option<crate::workspace_ui::drop_overlay::DropOverlayModel>,
    #[cfg(feature = "workspace-experimental")]
    pub file_drop_ui: crate::workspace_ui::drop_overlay::DropOverlayUi,
}

pub(super) struct RenameEntry {
    pub snapshot: Arc<rizz_core::Document>,
    pub revision: u64,
    pub clip: rizz_core::ClipId,
    pub edit: rune::TextEdit,
    // Rune also accesses the edit for focus and selection synchronization.
    // Tie rejection to the submitted value, never to an accessor invocation.
    pub rejected: Option<String>,
}

pub(super) struct FadeEntry {
    pub snapshot: Arc<rizz_core::Document>,
    pub revision: u64,
    pub rate: u32,
    pub clip: rizz_core::ClipId,
    pub edge: FadeEdge,
    pub floating: bool,
    pub edit: rune::TextEdit,
    pub rejected: Option<String>,
}

impl State {
    /// Page/tab changes retire browser drag feedback; a detached arrangement
    /// target must never remount as an active overlay with no drag in flight.
    pub(crate) fn clear_file_drop(&mut self) {
        self.file_drop = None;
        #[cfg(feature = "workspace-experimental")]
        {
            self.file_drop_overlay = None;
            self.file_drop_ui.pointer = None;
        }
    }

    // Shared windows retain independent focus, but share one inspector draft.
    pub(super) fn cancel_fade(&mut self, floating: bool) -> bool {
        self.fade_entry
            .take_if(|e| e.floating == floating)
            .is_some()
    }
}

/// Whether the hovered browser payload becomes a timed clip or applies to the
/// instrument already on a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDropKind {
    Audio,
    ForgePreset,
}

/// Where dropping the hovered browser file would place its clip. `lane == None`
/// is meaningful for audio: the import completion appends a new track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileDropTarget {
    pub lane: Option<usize>,
    pub tick: i64,
    pub kind: FileDropKind,
}

pub(super) struct ClipDrag {
    doc: Arc<rizz_core::Document>,
    ids: BTreeSet<rizz_core::ClipId>,
    grabbed: rizz_core::ClipId,
    pub spans: Vec<(usize, i64, i64)>,
}

impl ClipDrag {
    pub fn begin(s: &Studio, grabbed: rizz_core::ClipId, row: usize) -> Option<Self> {
        let doc = s.song.doc().clone();
        let anchor = doc.tracks().get(row)?.clip(grabbed)?;
        let mut spans = vec![(row, anchor.start().get(), anchor.end().get())];
        let ids = if s.edit.group.len() > 1 && s.edit.group.contains(&grabbed) {
            for (lane, track) in doc.tracks().iter().enumerate() {
                for c in track.clips() {
                    if c.id() != grabbed && s.edit.group.contains(&c.id()) {
                        spans.push((lane, c.start().get(), c.end().get()));
                    }
                }
            }
            if spans.len() != s.edit.group.len() {
                return None;
            }
            s.edit.group.clone()
        } else {
            BTreeSet::from([grabbed])
        };
        Some(Self {
            doc,
            ids,
            grabbed,
            spans,
        })
    }

    pub fn valid(&self, s: &Studio, id: rizz_core::ClipId) -> bool {
        self.grabbed == id
            && Arc::ptr_eq(&self.doc, s.song.doc())
            && (self.ids.len() == 1 || self.ids == s.edit.group)
    }

    pub fn bounded(&self, mut delta: i64, mut rows: isize) -> (i64, isize) {
        let last = self.doc.tracks().len() - 1;
        for &(row, start, end) in &self.spans {
            delta = delta.clamp(-start, i64::MAX - end);
            rows = rows.clamp(-(row as isize), (last - row) as isize);
        }
        (delta, rows)
    }

    pub fn commit(self, s: &mut Studio, delta: i64, rows: isize) {
        if self.ids.len() == 1 {
            let from = self.spans[0].0;
            s.move_to(self.grabbed, from, from.saturating_add_signed(rows), delta);
        } else {
            s.run(|ctl| ctl.move_selection(&self.ids, delta, rows));
            // Studio::run follows the primary ID but clears the secondary selection.
            s.edit.group = self.ids;
        }
    }
}

/// One edge-trim gesture. Like clip moves, the document is not edited while
/// the pointer travels: the ghost previews the bounded edge and one undoable
/// `TrimClip` command commits on release.
pub(super) struct ClipTrim {
    doc: Arc<rizz_core::Document>,
    clip: rizz_core::ClipId,
    edge: TrimEdge,
    row: usize,
    start: i64,
    end: i64,
    before: i64,
    after: i64,
    max_len: i64,
}

/// Convert a native-frame allowance to whole project ticks without rounding
/// outward past the available media.
fn available_ticks(map: &ConstantTempoMap, frames: i64) -> i64 {
    let ticks = map.samples_to_ticks(Samples(frames));
    if map.ticks_to_samples(ticks).get() <= frames {
        ticks.get()
    } else {
        (ticks.get() - 1).max(0)
    }
}

impl ClipTrim {
    pub fn begin(s: &Studio, clip: rizz_core::ClipId, row: usize, edge: TrimEdge) -> Option<Self> {
        let doc = s.song.doc().clone();
        let clip_ref = doc.tracks().get(row)?.clip(clip)?;
        let start = clip_ref.start().get();
        let end = clip_ref.end().get();
        let length = clip_ref.length().get();
        let (mut before, mut after, mut max_len) = (0, 0, length);
        if let Some(media) = doc.media().get(&clip_ref.media())
            && let Ok(map) = ConstantTempoMap::new(doc.tempo(), media.native_rate())
        {
            let frames = i64::try_from(media.length_frames()).unwrap_or(i64::MAX);
            let offset = clip_ref.source_offset().get();
            before = available_ticks(&map, offset);
            after = available_ticks(&map, (frames - offset - 1).max(0));
            max_len = available_ticks(&map, (frames - offset).max(0)).max(length);
        }
        Some(Self {
            doc,
            clip,
            edge,
            row,
            start,
            end,
            before,
            after,
            max_len,
        })
    }

    pub fn valid(&self, s: &Studio, clip: rizz_core::ClipId) -> bool {
        self.clip == clip && Arc::ptr_eq(&self.doc, s.song.doc())
    }

    pub fn row(&self) -> usize {
        self.row
    }

    /// Bound a snapped delta by timeline zero, minimum clip length, and the
    /// media available beyond either edge.
    pub fn bounded(&self, raw: i64) -> i64 {
        let length = self.end - self.start;
        match self.edge {
            TrimEdge::Start => raw.clamp(
                (-self.start).max(-self.before),
                (length - 1).min(self.after),
            ),
            TrimEdge::End => (raw + length).clamp(1, self.max_len) - length,
        }
    }

    pub fn span(&self, delta: i64) -> (i64, i64) {
        match self.edge {
            TrimEdge::Start => (self.start + delta, self.end),
            TrimEdge::End => (self.start, self.end + delta),
        }
    }

    pub fn commit(self, s: &mut Studio, delta: i64) {
        if delta != 0 {
            s.run(|ctl| ctl.trim_clip(self.clip, self.edge, delta));
        }
    }
}

/// One source-slip gesture. The clip never moves on the timeline and the
/// document is not written while the pointer travels: the waveform preview
/// slides with the pointer inside the fixed clip window, and one undoable
/// slip commits on release. Bounds come from the material itself — the
/// window can never slip before the first frame or past the last.
pub(super) struct ClipSlip {
    doc: Arc<rizz_core::Document>,
    clip: rizz_core::ClipId,
    map: ConstantTempoMap,
    offset: i64,
    before: i64,
    after: i64,
    preview: i64,
}

impl ClipSlip {
    pub fn begin(s: &Studio, clip: rizz_core::ClipId, row: usize) -> Option<Self> {
        let doc = s.song.doc().clone();
        let clip_ref = doc.tracks().get(row)?.clip(clip)?;
        let media = doc.media().get(&clip_ref.media())?;
        let map = ConstantTempoMap::new(doc.tempo(), media.native_rate()).ok()?;
        let frames = i64::try_from(media.length_frames()).unwrap_or(i64::MAX);
        let offset = clip_ref.source_offset().get();
        let length_frames = map.ticks_to_samples(clip_ref.length()).get();
        Some(Self {
            doc,
            clip,
            map,
            offset,
            // Slip-earlier room is the material before the window; slip-later
            // room is the material beyond the window end. Both floored to
            // whole ticks so the commit conversion can never cross a bound.
            before: available_ticks(&map, offset),
            after: available_ticks(&map, (frames - offset - length_frames).max(0)),
            preview: 0,
        })
    }

    pub fn valid(&self, s: &Studio, clip: rizz_core::ClipId) -> bool {
        self.clip == clip && Arc::ptr_eq(&self.doc, s.song.doc())
    }

    pub fn clip(&self) -> rizz_core::ClipId {
        self.clip
    }

    /// Bound a signed tick delta by the material on either side of the
    /// window: `before` ticks of earlier material, `after` of later.
    pub fn bounded(&self, raw: i64) -> i64 {
        raw.clamp(-self.before, self.after)
    }

    /// Move the preview to a bounded signed tick delta from the committed
    /// offset. Positive hears later material.
    pub fn slide(&mut self, raw: i64) {
        self.preview = self.bounded(raw);
    }

    /// The bounded tick delta a release would commit.
    pub fn delta(&self) -> i64 {
        self.preview
    }

    /// The source offset in native samples the preview currently shows.
    pub fn preview_offset(&self) -> i64 {
        self.offset + self.map.ticks_to_samples(Ticks(self.preview)).get()
    }

    /// The signed shift in native samples the preview applies to the
    /// committed offset.
    pub fn shift_samples(&self) -> i64 {
        self.map.ticks_to_samples(Ticks(self.preview)).get()
    }

    pub fn commit(self, s: &mut Studio) {
        if self.delta() != 0 {
            s.run(|ctl| ctl.slip_clip(self.clip, self.delta()));
        }
    }
}

/// Which end of a clip a fade handle governs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FadeEdge {
    In,
    Out,
}

/// One fade-handle gesture. Like trims and moves, the document is not edited
/// while the pointer travels: the clip overlay previews the bounded fade
/// length live and one undoable `SetFade` command commits on release. The
/// shared fade edit carries both ends atomically, so the end the pointer
/// never touched — and the curve shape — survive every commit intact, and a
/// cancelled gesture restores both ends exactly by never having written.
pub(super) struct ClipFade {
    doc: Arc<rizz_core::Document>,
    clip: rizz_core::ClipId,
    edge: FadeEdge,
    fade_in: i64,
    fade_out: i64,
    shape: FadeShape,
    length: i64,
    preview: i64,
}

impl ClipFade {
    pub fn begin(s: &Studio, clip: rizz_core::ClipId, row: usize, edge: FadeEdge) -> Option<Self> {
        let doc = s.song.doc().clone();
        let clip_ref = doc.tracks().get(row)?.clip(clip)?;
        let fade_in = clip_ref.fade_in().get();
        let fade_out = clip_ref.fade_out().get();
        let shape = clip_ref.fade_shape();
        let length = clip_ref.length().get();
        Some(Self {
            doc,
            clip,
            edge,
            fade_in,
            fade_out,
            shape,
            length,
            preview: match edge {
                FadeEdge::In => fade_in,
                FadeEdge::Out => fade_out,
            },
        })
    }

    pub fn valid(&self, s: &Studio, clip: rizz_core::ClipId) -> bool {
        self.clip == clip && Arc::ptr_eq(&self.doc, s.song.doc())
    }

    pub fn clip(&self) -> rizz_core::ClipId {
        self.clip
    }

    /// The effective fade lengths shown while the gesture travels: the
    /// dragged end follows the preview, the other end never moves.
    pub fn lengths(&self) -> (i64, i64) {
        match self.edge {
            FadeEdge::In => (self.preview, self.fade_out),
            FadeEdge::Out => (self.fade_in, self.preview),
        }
    }

    /// Bound a requested fade length by silence and the shared contract:
    /// both ends together never exceed the clip length.
    pub fn bounded(&self, raw: i64) -> i64 {
        let other = match self.edge {
            FadeEdge::In => self.fade_out,
            FadeEdge::Out => self.fade_in,
        };
        raw.clamp(0, (self.length - other).max(0))
    }

    /// Move the preview by a signed delta from the length the dragged end
    /// had when the gesture began, bounded by silence and the other end.
    pub fn slide(&mut self, delta: i64) {
        let base = match self.edge {
            FadeEdge::In => self.fade_in,
            FadeEdge::Out => self.fade_out,
        };
        self.preview = self.bounded(base + delta);
    }

    pub fn commit(self, s: &mut Studio) {
        let (fade_in, fade_out) = self.lengths();
        if (fade_in, fade_out) != (self.fade_in, self.fade_out) {
            s.run(|ctl| ctl.set_fade(self.clip, fade_in, fade_out, self.shape));
        }
    }
}

const STEPS: [(&str, i64); 5] = [
    ("1/16", PPQ / 4),
    ("1/8", PPQ / 2),
    ("Beat", PPQ),
    ("Bar", 4 * PPQ),
    ("Tick", 1),
];

pub(super) enum LoopAction {
    Back,
    Forward,
    Jump,
}

impl Studio {
    pub(super) fn rehearse(&mut self, action: LoopAction) {
        if self.record.active() {
            self.notice = "Commit or cancel the current take first".into();
            return;
        }
        if self.automation.active() {
            self.notice = "Finish or discard the automation pass first".into();
            return;
        }
        let doc = self.song.doc();
        let Some((start, end)) = doc.loop_range() else {
            self.notice = "No loop range · set a loop first".into();
            return;
        };
        let (start, end) = (start.get(), end.get());
        let Some(width) = end.checked_sub(start).filter(|&n| n > 0 && start >= 0) else {
            self.notice = "Invalid loop range · set a new loop first".into();
            return;
        };
        // Score::end is rounded up to a bar for display. Only clips count here.
        let Some(last_tick) = doc
            .tracks()
            .iter()
            .flat_map(|track| track.clips())
            .map(|clip| clip.end().get())
            .max()
        else {
            self.notice = "Add a clip to the arrangement first".into();
            return;
        };
        let shifted = match action {
            LoopAction::Jump => {
                if start > last_tick {
                    self.notice = "Loop start is beyond the last clip".into();
                    return;
                }
                return self.seek(start);
            }
            _ if !doc.loop_enabled() => {
                self.notice = "Enable the loop before moving it".into();
                return;
            }
            LoopAction::Back => start.checked_sub(width).map(|left| (left, start)),
            LoopAction::Forward => end.checked_add(width).map(|right| (end, right)),
        };
        let Some(range) = shifted.filter(|&(a, b)| a >= 0 && b <= last_tick) else {
            self.notice = "The full loop must fit between zero and the last clip end".into();
            return;
        };
        self.run(|ctl| ctl.set_loop(Some(range), true));
    }

    pub fn selected(&self) -> Option<&Clip> {
        self.song
            .doc()
            .tracks()
            .get(self.track)?
            .clips()
            .get(self.clip)
            .map(AsRef::as_ref)
    }
    pub(super) fn move_to(&mut self, id: rizz_core::ClipId, from: usize, to: usize, dx: i64) {
        let Some(track) = self.song.doc().tracks().get(to) else {
            return;
        };
        let dest = (from != to).then_some(track.id());
        self.run(|c| c.move_clip_to(id, dx, dest));
        if let Some(index) = self.song.doc().tracks()[to]
            .clips()
            .iter()
            .position(|c| c.id() == id)
        {
            self.select_clip(to, index);
        }
    }
    pub(super) fn drag_step(&self) -> i64 {
        STEPS[self.edit.grid].1
    }
    pub(super) fn drag_step_name(&self) -> &'static str {
        STEPS[self.edit.grid].0
    }
    pub(super) fn clipboard_is_empty(&self) -> bool {
        self.edit.clipboard.is_empty()
    }
    /// Paste the existing arrangement clipboard at an explicit arrangement
    /// position. This is the same controller paste operation the Edit page and
    /// Ctrl+V use; only the insertion tick comes from the clicked timeline
    /// location rather than the playhead.
    pub(super) fn paste_clip_at(&mut self, lane: usize, tick: i64) {
        let Some(track) = self.song.doc().tracks().get(lane).map(|track| track.id()) else {
            self.notice = "Choose a track for paste".into();
            return;
        };
        let contents = self.edit.clipboard.clone();
        let mut pasted = None;
        self.run(|ctl| {
            pasted = Some(ctl.paste_clip(&contents, track, tick)?);
            Ok(())
        });
        if let Some(id) = pasted
            && let Some(index) = self
                .song
                .doc()
                .tracks()
                .get(lane)
                .and_then(|track| track.clips().iter().position(|clip| clip.id() == id))
        {
            self.select_clip(lane, index);
        }
    }
    pub(super) fn apply_action(&mut self, cmd: &str) {
        self.apply_at(cmd, self.position);
    }

    pub(super) fn split_at(&mut self, tick: i64) {
        self.apply_at("split", tick);
    }

    fn apply_at(&mut self, cmd: &str, pos: i64) {
        let step = STEPS[self.edit.grid].1;
        let bpm = self.song.doc().tempo().get();
        let count = self.song.doc().tracks().len();
        match cmd {
            "select-all" => {
                self.edit.group = self
                    .song
                    .doc()
                    .tracks()
                    .iter()
                    .flat_map(|t| t.clips())
                    .map(|c| c.id())
                    .collect();
                if self.selected().is_none()
                    && let Some(i) = self
                        .song
                        .doc()
                        .tracks()
                        .iter()
                        .position(|t| !t.clips().is_empty())
                {
                    self.track = i;
                    self.clip = 0;
                }
                return;
            }
            "step" => {
                self.edit.grid = (self.edit.grid + 1) % STEPS.len();
                return;
            }
            "tempo-up" | "tempo-down" => {
                return self.run(|c| c.set_tempo(bpm + if cmd == "tempo-up" { 1. } else { -1. }));
            }
            "loop" => {
                let enabled = !self.song.doc().loop_enabled();
                let range = self
                    .song
                    .doc()
                    .loop_range()
                    .map(|(a, b)| (a.get(), b.get()))
                    .unwrap_or((0, self.song.end as i64));
                return self.run(|c| c.set_loop(Some(range), enabled));
            }
            "loop-1" | "loop-2" | "loop-4" | "loop-8" => {
                let bars = match cmd {
                    "loop-1" => 1,
                    "loop-2" => 2,
                    "loop-4" => 4,
                    _ => 8,
                };
                let start = pos / (4 * PPQ) * (4 * PPQ);
                return self.run(|c| {
                    c.set_loop(Some((start, start.saturating_add(bars * 4 * PPQ))), true)
                });
            }
            "track-forge" => {
                return crate::tracks::create(self, crate::tracks::Create::Forge);
            }
            "track-add" => {
                return crate::tracks::create(self, crate::tracks::Create::Audio);
            }
            _ => {}
        }
        let Some(track) = self.song.doc().tracks().get(self.track).map(|t| t.id()) else {
            self.notice = "Add a track first".into();
            return;
        };
        let mut select = None;
        let mut duplicates = Vec::new();
        if cmd == "paste" {
            let contents = self.edit.clipboard.clone();
            self.run(|c| {
                select = Some(c.paste_clip(&contents, track, pos)?);
                Ok(())
            });
        } else if matches!(cmd, "track-up" | "track-down") {
            let target = if cmd == "track-up" {
                self.track.saturating_sub(1)
            } else {
                (self.track + 1).min(count - 1)
            };
            self.run(|c| c.reorder_track(track, target));
            self.first = self
                .first
                .min(self.track)
                .max((self.track + 1).saturating_sub(self.visible_rows.get()));
        } else {
            let Some(clip) = self.selected() else {
                self.notice = "Select a clip first".into();
                return;
            };
            let id = clip.id();
            let mut range = (clip.start().get(), clip.end().get());
            let mut ids = vec![id];
            if self.edit.group.len() > 1 {
                if !matches!(cmd, "copy" | "cut" | "duplicate" | "delete" | "loop-clip") {
                    self.notice = "Select one clip for this edit".into();
                    return;
                }
                for other in self
                    .song
                    .doc()
                    .tracks()
                    .iter()
                    .flat_map(|t| t.clips())
                    .filter(|c| self.edit.group.contains(&c.id()) && c.id() != id)
                {
                    ids.push(other.id());
                    range.0 = range.0.min(other.start().get());
                    range.1 = range.1.max(other.end().get());
                }
            }
            let (a, b, curve) = (
                clip.fade_in().get(),
                clip.fade_out().get(),
                clip.fade_shape(),
            );
            let mut copied = None;
            self.run(|c| match cmd {
                "cut" | "copy" => {
                    let data = c.copy_selection(&ids)?;
                    if cmd == "cut" {
                        c.delete_selection(&ids)?;
                    }
                    copied = Some(data);
                    Ok(())
                }
                "duplicate" => {
                    duplicates = c.duplicate_selection_ids(&ids)?;
                    select = duplicates.first().copied();
                    Ok(())
                }
                "split" => {
                    select = Some(c.split_clip(id, pos)?);
                    Ok(())
                }
                "delete" => c.delete_selection(&ids),
                "left" => c.move_clip(id, -step),
                "right" => c.move_clip(id, step),
                "start-earlier" => c.trim_clip(id, TrimEdge::Start, -step),
                "start-later" => c.trim_clip(id, TrimEdge::Start, step),
                "end-earlier" => c.trim_clip(id, TrimEdge::End, -step),
                "end-later" => c.trim_clip(id, TrimEdge::End, step),
                "fade-in" => c.set_fade(id, a.saturating_add(step), b, curve),
                "fade-out" => c.set_fade(id, a, b.saturating_add(step), curve),
                "reset-fades" => c.set_fade(id, 0, 0, curve),
                "curve" => c.set_fade(
                    id,
                    a,
                    b,
                    if curve == FadeShape::Linear {
                        FadeShape::EqualPower
                    } else {
                        FadeShape::Linear
                    },
                ),
                "loop-clip" => c.set_loop(Some(range), true),
                _ => anyhow::bail!("Unknown edit"),
            });
            if let Some(data) = copied {
                self.edit.clipboard = data;
                self.notice = "Clip on clipboard  /  Paste at playhead".into();
            }
        }
        if let Some(id) = select
            && let Some(index) = self.song.doc().tracks()[self.track]
                .clips()
                .iter()
                .position(|c| c.id() == id)
        {
            self.select_clip(self.track, index);
            // Select the whole copy after reindexing. Otherwise Delete removes
            // just its first member, leaving the other tracks extended.
            if duplicates.len() > 1 {
                self.edit.group.extend(duplicates);
            }
        }
    }
}

pub fn shortcut(s: &mut Studio, event: &KeyEvent) -> bool {
    if !matches!(s.page, Page::Arrange | Page::Edit) {
        return false;
    }
    let action = match &event.key {
        Key::Command('a') => "select-all",
        Key::Command('c') => "copy",
        Key::Command('x') => "cut",
        Key::Command('v') => "paste",
        Key::Command('d') => "duplicate",
        Key::Delete => "delete",
        Key::Text(k) if k == "s" => "split",
        Key::Text(k) if k == "l" => "loop",
        Key::Text(k) if k == "i" => {
            super::bottom::select_keep_editor(s);
            return true;
        }
        Key::Command('+' | '=') => {
            s.zoom_at(true, None);
            return true;
        }
        Key::Command('-') => {
            s.zoom_at(false, None);
            return true;
        }
        Key::Command('0') => {
            s.zoom = 1;
            s.left = 0.;
            return true;
        }
        _ => return false,
    };
    s.apply_action(action);
    true
}

pub fn dock(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let mut panel = el().key("edit-dock").size(w, h).fill(p.panel);
    let clip = s.selected();
    let desc = clip.map_or_else(
        || "No clip selected".to_string(),
        |c| {
            format!(
                "{}    /    {} ticks    /    fades  {} : {}    /    at sample {}",
                c.name().chars().take(28).collect::<String>(),
                c.length().get(),
                c.fade_in().get(),
                c.fade_out().get(),
                c.source_offset().get()
            )
        },
    );
    let grid = format!("Step  {}", STEPS[s.edit.grid].0);
    let curve = if clip.is_some_and(|c| c.fade_shape() == FadeShape::Linear) {
        "Linear"
    } else {
        "Equal power"
    };
    let groups: [(&str, &[(&str, &str)]); 4] = [
        (
            "CLIP",
            &[
                ("copy", "Copy"),
                ("cut", "Cut"),
                ("paste", "Paste"),
                ("duplicate", "Duplicate"),
                ("split", "Split here"),
                ("delete", "Delete"),
            ],
        ),
        (
            "POSITION",
            &[
                ("step", &grid),
                ("left", "Move −"),
                ("right", "Move +"),
                ("start-earlier", "Start −"),
                ("start-later", "Start +"),
                ("end-earlier", "End −"),
                ("end-later", "End +"),
            ],
        ),
        (
            "FADES",
            &[
                ("fade-in", "Fade in +"),
                ("fade-out", "Fade out +"),
                ("curve", curve),
                ("reset-fades", "Clear fades"),
            ],
        ),
        (
            "SESSION",
            &[
                ("track-add", "Add track"),
                ("track-up", "Track up"),
                ("track-down", "Track down"),
                ("loop-clip", "Loop clip"),
                ("loop-1", "1 bar"),
                ("loop-2", "2 bars"),
                ("loop-4", "4 bars"),
                ("loop-8", "8 bars"),
            ],
        ),
    ];
    for (row, (name, commands)) in groups.into_iter().enumerate() {
        let y = 12. + row as f32 * 36.;
        panel = panel.child(
            p.label(name, 11., 700., p.dim)
                .absolute(18. * u, (y + 7.) * u),
        );
        for (i, &(key, label)) in commands.iter().enumerate() {
            panel = panel.child(
                p.control(key, label, 104., key == "step", move |s| {
                    s.apply_action(key)
                })
                .absolute((126. + 110. * i as f32) * u, y * u),
            );
        }
    }
    panel
        .child(
            p.label(desc, 12., 600., p.accent)
                .absolute(806. * u, 19. * u),
        )
        .child(
            p.label("Split and paste use the playhead", 12., 500., p.dim)
                .absolute(592. * u, 91. * u),
        )
}

pub(super) fn begin_tempo(s: &mut Studio, tx: &mut rune::Tx) {
    let value = s.song.doc().tempo().get().to_string();
    let mut entry = rune::TextEdit::new(&value);
    entry.set_selection(0, value.len());
    s.edit.tempo_entry = Some(entry);
    tx.instant();
}

fn submit_tempo(s: &mut Studio, tx: &mut rune::Tx) {
    let Some(entry) = &s.edit.tempo_entry else {
        return;
    };
    let parsed = entry.text.trim().parse::<f64>();
    if let Ok(value) = parsed
        && (20.0..=999.0).contains(&value)
    {
        s.run(|c| c.set_tempo(value));
        if s.notice.is_empty() {
            s.edit.tempo_entry = None;
            tx.focus("tempo", true);
            tx.instant();
            return;
        }
    } else {
        s.notice = "Enter 20–999 BPM, for example 112.5".into();
    }
    tx.focus("tempo-entry", false);
    tx.instant();
}

pub fn transport(s: &Studio, p: &Palette) -> El {
    let u = p.scale;
    let bpm = s.song.doc().tempo().get();
    let mut tempo = el()
        .key("tempo")
        .role("slider")
        .label("Tempo in BPM")
        .help("Up and Down adjust tempo by 1 BPM. Press Enter to type a tempo.")
        .on_key_preview(|s: &mut Studio, ev, tx| {
            if ev.key != Key::Enter {
                return false;
            }
            begin_tempo(s, tx);
            true
        })
        .focusable(true)
        .focus_ring(2., 1., p.accent)
        .size(73. * u, 28. * u)
        .a11y_value(format!("{bpm:.1} BPM"))
        .range_value(bpm, 20., 999.)
        .on_step(|s: &mut Studio, step, _| {
            let next = (s.song.doc().tempo().get() + step as f64).clamp(20., 999.);
            s.run(|c| c.set_tempo(next));
        })
        .on_set_value(|s: &mut Studio, value, _| s.run(|c| c.set_tempo(value)));
    for (i, (cmd, text, help)) in [
        (
            "tempo-down",
            "−",
            "Decrease tempo by 1 BPM. With tempo focused, press Down.",
        ),
        (
            "tempo-up",
            "+",
            "Increase tempo by 1 BPM. With tempo focused, press Up.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        tempo = tempo.child(
            p.control(cmd, text, 34., false, move |s| s.apply_action(cmd))
                .help(help)
                .role("presentation")
                .focusable(false)
                .absolute(i as f32 * 39. * u, 0.),
        );
    }
    if let Some(entry) = &s.edit.tempo_entry {
        tempo = rune::text_input(entry, rune::TextStyle::new(14. * u, 600.))
            .key("tempo-entry")
            .label("Tempo · 20 to 999 BPM")
            .single_line()
            .size(73. * u, 28. * u)
            .padding(4. * u)
            .fill(p.bg)
            .color(p.accent)
            .border(1., p.accent)
            .on_mount(|_: &mut Studio, tx| tx.focus("tempo-entry", false))
            .on_edit_opt(|s: &mut Studio| s.edit.tempo_entry.as_mut())
            .on_focus_change(|s: &mut Studio, focused, _| {
                if !focused {
                    s.edit.tempo_entry = None;
                }
            })
            .on_submit(submit_tempo);
    }
    let loop_help = match s.song.doc().loop_range() {
        Some((start, end)) if s.song.doc().loop_enabled() => format!(
            "Loop on · ticks {}–{}. Enter turns looping off; the range is kept.",
            start.get(),
            end.get()
        ),
        Some((start, end)) => format!(
            "Loop off · range ticks {}–{}. Enter turns looping on.",
            start.get(),
            end.get()
        ),
        None => format!(
            "No loop range. Enter sets ticks 0–{} and toggles looping.",
            s.song.end as i64
        ),
    };
    el().size(146. * u, 28. * u)
        .child(tempo.absolute(0., 0.))
        .child(
            p.control("loop", "Loop", 68., s.song.doc().loop_enabled(), |s| {
                s.apply_action("loop")
            })
            .role("switch")
            .checked(s.song.doc().loop_enabled())
            .label("Toggle loop")
            .help(loop_help)
            .press_on_return()
            .absolute(78. * u, 0.),
        )
}

#[test]
fn transport_tempo_help_matches_pointer_and_keyboard_steps() -> anyhow::Result<()> {
    use rune::{Env, Runtime};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(crate::Score::load(&path, true)?),
        crate::view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    let initial = rt.state.song.doc().tempo().get();
    let history = rt.state.song.ctl.undo_stack().undo_len();
    let tree = rt.accessibility_tree();
    let (_, slider) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("tempo"))
        .unwrap();
    let help = slider.description().expect("keyboard tempo help");
    for word in ["Up", "Down", "1 BPM", "Enter"] {
        assert!(help.contains(word), "{help}");
    }
    for (id, direction, arrow, delta) in [
        ("tempo-down", "Decrease", "Down", -1.),
        ("tempo-up", "Increase", "Up", 1.),
    ] {
        let (x, y) = rt.find(id).unwrap();
        assert!(rt.contains("tempo", x, y) && !rt.contains("loop", x, y));
        rt.pointer_move(x, y);
        rt.frame(0.2);
        rt.frame(0.7);
        let (hint, _) = rt.help_tooltip().expect("directional BPM tooltip");
        assert!(
            hint.contains(direction) && hint.contains("1 BPM") && hint.contains(arrow),
            "{hint}"
        );
        let before = rt.state.song.doc().tempo().get();
        rt.click(id);
        assert_eq!(rt.state.song.doc().tempo().get(), before + delta);
    }
    rt.update(|_, tx| tx.focus("tempo", true));
    rt.frame(0.016);
    for (key, expected) in [(Key::Up, initial + 1.), (Key::Down, initial)] {
        assert_eq!(rt.presented_focus_key(), Some("tempo"));
        rt.key(KeyEvent::from(key.clone()));
        rt.key_up(KeyEvent::from(key));
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().tempo().get(), expected);
    }
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 4);
    Ok(())
}

#[test]
fn loop_help_reports_the_exact_range_and_whole_arrangement_default() -> anyhow::Result<()> {
    use rune::{Env, Runtime};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(crate::Score::load(&path, true)?),
        crate::view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    let help = |rt: &Runtime<Studio>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("loop"))
            .and_then(|e| e.help)
            .expect("loop control help")
    };
    let initial = help(&rt);
    assert!(
        initial.contains("Loop on")
            && initial.contains("ticks 0–15360")
            && initial.contains("Enter")
            && !initial.contains("Space"),
        "{initial}"
    );
    // Turning the loop off keeps the existing range; the help reports both
    // the disabled state and the surviving ticks.
    rt.click("loop");
    rt.frame(0.016);
    assert!(!rt.state.song.doc().loop_enabled());
    assert_eq!(
        rt.state
            .song
            .doc()
            .loop_range()
            .map(|(start, end)| (start.get(), end.get())),
        Some((0, 15360))
    );
    let off = help(&rt);
    assert!(
        off.contains("Loop off") && off.contains("ticks 0–15360"),
        "{off}"
    );
    // With no range, the production toggle creates 0..song.end; say so
    // before the press instead of implying an existing region.
    rt.update(|s, tx| {
        s.run(|ctl| ctl.set_loop(None, false));
        tx.instant();
    });
    rt.frame(0.016);
    let end = rt.state.song.end as i64;
    let none = help(&rt);
    assert!(
        none.contains("No loop range") && none.contains(&format!("0–{end}")),
        "{none}"
    );
    rt.click("loop");
    rt.frame(0.016);
    assert_eq!(
        rt.state
            .song
            .doc()
            .loop_range()
            .map(|(start, end)| (start.get(), end.get())),
        Some((0, end))
    );
    assert!(rt.state.song.doc().loop_enabled());
    Ok(())
}

#[test]
fn loop_focused_enter_toggles_while_space_stays_transport() -> anyhow::Result<()> {
    use rune::{Env, Runtime};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(crate::Score::load(&path, true)?),
        crate::view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("loop", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("loop"));
    let initial = rt.state.song.doc().loop_enabled();
    // Enter reaches the focused switch via press_on_return.
    let enter = KeyEvent::from(Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.doc().loop_enabled(),
        !initial,
        "{}",
        rt.state.notice
    );
    // Space is claimed by the production transport capture, never forwarded
    // to the focused loop switch.
    let space = KeyEvent::from(Key::Text(" ".into()));
    let mut captured = false;
    rt.update(|s, tx| captured = crate::studio_key_capture(s, &space, tx));
    assert!(captured, "Space capture claims transport");
    rt.frame(0.016);
    assert_eq!(rt.state.song.doc().loop_enabled(), !initial);
    Ok(())
}

#[test]
fn numeric_tempo_retries_commits_once_and_cancels() -> anyhow::Result<()> {
    use rune::{Env, Runtime};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(crate::Score::load(&path, true)?),
        crate::view,
        (1920., 1080.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    let before = rt.state.song.ctl.undo_stack().undo_len();
    let key = |rt: &mut Runtime<Studio>, k: Key| {
        let event = KeyEvent::from(k);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    rt.click("tempo-readout");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("tempo-entry"));
    key(&mut rt, Key::Text("11".into()));
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before);
    key(&mut rt, Key::Text("2.5".into()));
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.song.doc().tempo().get(), 112.5);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before + 1);
    rt.click("tempo-readout");
    rt.frame(0.016);
    rt.frame(0.016);
    key(&mut rt, Key::Text("128".into()));
    key(&mut rt, Key::Escape);
    assert!(rt.state.edit.tempo_entry.is_none());
    assert_eq!(rt.state.song.doc().tempo().get(), 112.5);
    Ok(())
}

#[test]
fn duplicate_then_delete_restores_sixteen_bars_across_tracks() -> anyhow::Result<()> {
    use rizz_core::time::TICKS_PER_BAR as BAR;
    struct Folder(std::path::PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = Folder(std::env::temp_dir().join(format!("span-{}", rizz_core::ClipId::new())));
    std::fs::create_dir(&dir.0)?;
    let path = super::Controller::create(&dir.0.join("Span.rizz"))?;
    let mut score = super::score::Score::load(&path, true)?;
    let a = score.doc().tracks()[0].id();
    let b = score.ctl.add_track("Bass")?;
    let left = score.ctl.append_midi(a)?;
    let right = score.ctl.append_midi(b)?;
    for clip in [left, right] {
        score.ctl.move_clip(clip, 15 * BAR)?;
    }
    score.reindex();
    let mut studio = Studio::new(score);
    for grouped in [false, true] {
        studio.select_clip(0, 0);
        if grouped {
            studio.edit.group = BTreeSet::from([left, right]);
        }
        assert_eq!(studio.song.end, (16 * BAR) as f32);
        studio.apply_action("duplicate");
        assert_eq!(studio.song.end, (17 * BAR) as f32, "{}", studio.notice);
        assert_eq!(studio.selected().unwrap().start().get(), 16 * BAR);
        studio.apply_action("delete");
        assert_eq!(studio.song.end, (16 * BAR) as f32, "{}", studio.notice);
        assert_eq!(studio.song.clips, 2);
        assert_eq!(studio.song.doc().tracks()[0].clips()[0].id(), left);
        assert_eq!(studio.song.doc().tracks()[1].clips()[0].id(), right);
        studio.run(|ctl| ctl.undo().map(drop));
        assert_eq!(studio.song.end, (17 * BAR) as f32);
        studio.run(|ctl| ctl.redo().map(drop));
        assert_eq!(studio.song.end, (16 * BAR) as f32);
    }
    Ok(())
}

#[test]
fn shift_selected_drag_previews_cancels_and_moves_together() -> anyhow::Result<()> {
    use rune::{Env, Mods, PhysicalInput, Runtime};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/night-market/Night Market.rizz.json");
    let score = super::score::Score::load(&path, true)?;
    let original = score.doc().clone();
    let a = original.tracks()[0].clips()[0].id();
    let b = original.tracks()[1].clips()[0].id();
    let mut rt = Runtime::new(
        Studio::new(score),
        super::view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.settle_all();
    rt.click(&format!("clip-{a}"));
    let (x, y) = rt.find(&format!("clip-{b}")).unwrap();
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(0.016);
    assert_eq!(rt.state.edit.group, BTreeSet::from([a, b]));
    rt.pointer_down(x, y);
    rt.pointer_move(x - 20., y - 45.);
    rt.frame(0.016);
    assert_eq!(rt.state.edit.ghost.as_ref().unwrap().len(), 2);
    assert_eq!(
        rt.state.edit.drag.as_ref().unwrap().bounded(-240, -1),
        (0, 0)
    );
    rt.cancel_pointer();
    rt.frame(0.016);
    assert!(rt.state.edit.ghost.is_none());
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    rt.pointer_down(x, y);
    rt.pointer_move(x + 40., y);
    rt.pointer_up(x + 40., y);
    rt.frame(0.016);
    let tracks = rt.state.song.doc().tracks();
    let delta = tracks[0].clip(a).unwrap().start().get();
    assert!(delta > 0, "{}", rt.state.notice);
    assert_eq!(tracks[1].clip(b).unwrap().start().get(), 3840 + delta);
    assert_eq!(rt.state.edit.group, BTreeSet::from([a, b]));
    assert_eq!(rt.state.selected().unwrap().id(), a);
    rt.click("Undo");
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn duplicate_action_uses_next_free_space_then_copies_trimmed_fades() -> anyhow::Result<()> {
    use rune::{Env, Runtime};
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut studio = Studio::new(crate::Score::load(&path, true)?);
    studio.switch(Page::Arrange);
    let mut rt = Runtime::new(studio, crate::view, (1100., 620.), Env::new(true, 1.));
    rt.frame(0.);
    rt.settle_all();
    rt.state.notice.clear();
    let lane = rt.state.song.doc().tracks()[0].clone();
    let source = lane.clips()[0].id();
    rt.state.select_clip(0, 0);
    rt.frame(0.016);

    let untouched = rt.state.song.doc().clone();
    let undo = rt.state.song.ctl.undo_stack().undo_len();
    rt.state.apply_action("duplicate");
    assert!(rt.state.notice.is_empty(), "{}", rt.state.notice);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo + 1);
    let shifted = rt.state.selected().unwrap().id();
    assert_ne!(shifted, source);
    let lane = rt.state.song.doc().tracks()[0].clone();
    assert_eq!(lane.clips().len(), 3);
    assert_eq!(
        (
            lane.clip(shifted).unwrap().start(),
            lane.clip(shifted).unwrap().end()
        ),
        (Ticks(15360), Ticks(23040))
    );
    rt.state.undo();
    assert!(Arc::ptr_eq(&untouched, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
    rt.state.select_clip(0, 0);
    assert_eq!(rt.state.selected().unwrap().id(), source);

    rt.state.run(|ctl| {
        ctl.trim_clip(source, TrimEdge::End, -3840)?;
        ctl.set_fade(source, 120, 240, FadeShape::EqualPower)
    });
    assert!(rt.state.notice.is_empty(), "{}", rt.state.notice);
    let ready = rt.state.song.doc().clone();
    rt.state.apply_action("duplicate");
    assert!(rt.state.notice.is_empty(), "{}", rt.state.notice);
    let lane = rt.state.song.doc().tracks()[0].clone();
    assert_eq!(lane.clips().len(), 3);
    let duplicate = rt.state.selected().unwrap().id();
    assert_ne!(duplicate, source);
    let copy = lane.clip(duplicate).unwrap();
    let original = lane.clip(source).unwrap();
    assert_eq!((copy.start(), copy.end()), (Ticks(3840), Ticks(7680)));
    assert_eq!(copy.source_offset(), original.source_offset());
    assert_eq!(
        (copy.fade_in(), copy.fade_out(), copy.fade_shape()),
        (Ticks(120), Ticks(240), FadeShape::EqualPower)
    );
    rt.settle_all();

    rt.state.undo();
    assert!(Arc::ptr_eq(&ready, rt.state.song.doc()), "one Studio undo");
    assert_eq!(rt.state.song.doc().tracks()[0].clips().len(), 2);
    rt.state.redo();
    assert_eq!(rt.state.song.doc().tracks()[0].clips().len(), 3);
    assert!(rt.state.song.doc().tracks()[0].clip(duplicate).is_some());
    Ok(())
}
