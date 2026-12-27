//! Mounted as sampler::arrangement so a handoff can reuse the real draft,
//! gesture guards and active pad without making sampler state public.
use super::{Page, Studio, can_leave_draft, wave};
use crate::{edit::ctxmenu, timeline_tools};
use rune::Tx;

fn editing_cuts(s: &Studio) -> bool {
    wave::edits::busy(s)
}

// Check before select_clip: changing the selection would make an outstanding
// Detect proposal invisible and invalidate its Apply / Cancel controls.
pub(crate) fn can_target(s: &mut Studio, lane: usize, index: usize, id: rizz_core::ClipId) -> bool {
    if ctxmenu::blocked(s) || !matches!(s.page, Page::Arrange | Page::Edit) {
        return false;
    }
    if s.song
        .doc()
        .tracks()
        .get(lane)
        .and_then(|t| t.clips().get(index))
        .is_none_or(|c| c.id() != id)
    {
        s.notice = "Clip changed · reopen the menu".into();
        return false;
    }
    if (s.track, s.clip) != (lane, index) {
        if editing_cuts(s) || s.edit.rename_entry.is_some() || s.edit.fade_entry.is_some() {
            s.notice = "Finish the clip edit or resolve the cut preview first".into();
            return false;
        }
        if let Err(reason) = instrument_ready(s) {
            s.notice = reason.into();
            return false;
        }
    }
    true
}

type Ready = Result<(), &'static str>;

fn instrument_ready(s: &Studio) -> Ready {
    if crate::forge::pending(s) || s.forge.replace.is_some() {
        return Err("Finish the Forge draft first");
    }
    #[cfg(feature = "manifold-experimental")]
    if crate::native_part::draft_pending(s) || crate::native_part::print_pending(s) {
        return Err("Finish the Strings draft first");
    }
    Ok(())
}

fn ready(s: &Studio) -> Ready {
    if s.page != Page::Arrange {
        return Err("Select audio in Arrange");
    }
    if ctxmenu::blocked(s) {
        return Err("Close the dialog first");
    }
    if s.lost {
        return Err("Restore audio first");
    }
    if s.automation.active()
        || s.record.active()
        || s.midiin.active()
        || s.performance_take.active()
    {
        return Err("Finish the current pass first");
    }
    instrument_ready(s)?;
    if editing_cuts(s) {
        return Err("Finish the drag or cut preview");
    }
    if s.song.ctl.undo_stack().in_gesture()
        || s.song.ctl.browser_import_active()
        || crate::mix::busy(s)
        || crate::mix::exact_entry_open(s)
        || s.edit.file_drop.is_some()
        || s.edit.drag.is_some()
        || s.edit.trim_drag.is_some()
        || s.edit.fade_drag.is_some()
        || s.edit.slip_drag.is_some()
        || s.edit.tempo_entry.is_some()
        || s.edit.rename_entry.is_some()
        || s.edit.fade_entry.is_some()
    {
        return Err("Finish the current edit first");
    }
    s.edit.context.sample_status(s)
}

// Only the inline editor reads a ruler selection. A full-page kit would
// silently substitute the entire trimmed clip, including different cuts.
fn destination(s: &Studio, pads: bool) -> Ready {
    if timeline_tools::selection(s).is_some() {
        if pads {
            return Err("Clear the ruler range for pads");
        }
        if s.layout.float_editor {
            return Err("Dock the editor for a range");
        }
    }
    Ok(())
}

pub(crate) fn entries(s: &Studio) -> [ctxmenu::Entry; 2] {
    let status = ready(s);
    let row = |key, name: &str, pads| match status.and_then(|()| destination(s, pads)) {
        Ok(()) => ctxmenu::Entry::item(key, name, "", true),
        Err(reason) => ctxmenu::Entry::item(key, format!("{name}\n{reason}"), "", false),
    };
    [
        row(ctxmenu::OPEN_SAMPLE, "Open in sampler", false),
        row(ctxmenu::SLICE_PADS, "Slice to pads", true),
    ]
}

pub(crate) fn open_selected(s: &mut Studio, tx: &mut Tx) {
    reveal(s, tx, false);
}

pub(crate) fn slice_to_pads(s: &mut Studio, tx: &mut Tx) {
    reveal(s, tx, true);
}

fn reveal(s: &mut Studio, tx: &mut Tx, pads: bool) {
    if let Err(reason) = ready(s).and_then(|()| destination(s, pads)) {
        s.notice = reason.into();
        return;
    }
    if !can_leave_draft(s) {
        return;
    }
    let key = if timeline_tools::selection(s).is_some() {
        if !timeline_tools::sampler_visible(s) {
            timeline_tools::show(s, timeline_tools::Tool::Sampler);
        }
        if !timeline_tools::sampler_visible(s) {
            return;
        }
        "inline-sampler-pad"
    } else {
        s.switch(Page::Sampler);
        if s.page != Page::Sampler {
            return;
        }
        // Both views use State::boundaries. Keep hand-edited cuts, expression,
        // step sequence and current pad. Printing remains an explicit action.
        s.sampler.bank_open = pads;
        if pads {
            "sampler-bank-pad"
        } else {
            "sampler-pad"
        }
    };
    tx.focus_when_shown(format!("{key}-{}", s.sampler.pad), true);
    tx.instant();
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
