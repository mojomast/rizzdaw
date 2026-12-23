//! Timeline-order navigation; clip storage order need not match the song.
use super::*;
use rizz_core::Track;
use std::cell::RefCell;

#[derive(Clone, Copy)]
struct Hop {
    index: usize,
    skipped: usize,
    gap: i64,
}

struct Neighbors {
    track: Weak<Track>,
    index: usize,
    hops: [Option<Hop>; 2],
}

#[derive(Default)]
pub(super) struct Cache(RefCell<Option<Neighbors>>);

// Decode only as far as the first writable clip on each side. A weak key
// invalidates on trim, paste, lock or undo and never pins an old document.
fn neighbor(s: &Studio, forward: bool) -> Option<Hop> {
    let track = s.song.doc().tracks().get(s.track)?;
    let clips = track.clips();
    let current = clips.get(s.clip)?;
    let mut cache = s.notes.navigation.0.borrow_mut();
    if let Some(saved) = cache.as_ref()
        && saved.index == s.clip
        && saved
            .track
            .upgrade()
            .is_some_and(|old| Arc::ptr_eq(&old, track))
    {
        return saved.hops[usize::from(forward)];
    }
    let mut order: Vec<_> = (0..clips.len()).collect();
    order.sort_unstable_by_key(|&i| (clips[i].start().get(), i));
    let here = order.iter().position(|&i| i == s.clip)?;
    let find = |next: bool| {
        let mut at = here;
        for skipped in 0..order.len() {
            at = if next { at + 1 } else { at.checked_sub(1)? };
            let index = *order.get(at)?;
            let clip = &clips[index];
            if Controller::editable_midi_grid(track, clip).is_ok() {
                let gap = if next {
                    clip.start().get().saturating_sub(current.end().get())
                } else {
                    current.start().get().saturating_sub(clip.end().get())
                };
                return Some(Hop {
                    index,
                    skipped,
                    gap,
                });
            }
        }
        None
    };
    let hops = [find(false), find(true)];
    *cache = Some(Neighbors {
        track: Arc::downgrade(track),
        index: s.clip,
        hops,
    });
    hops[usize::from(forward)]
}

pub(super) fn available(s: &Studio, forward: bool) -> bool {
    neighbor(s, forward).is_some()
}

// Unlike normal navigation, step carry may not skip even a single tick or
// silently land on top of another attack. Check before clearing selection.
fn carry_target(s: &Studio) -> Result<(usize, i64), &'static str> {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        return Err("Finish the note gesture first");
    }
    let source = current(s).ok_or("Select a MIDI clip first")?;
    let track = &s.song.doc().tracks()[s.track];
    let grid =
        Controller::editable_midi_grid(track, source).map_err(|_| "Select editable MIDI first")?;
    let played = s.song.ctl.midi_window(source);
    if played.is_empty() || step_tick(s, source) != played.end || played.end > grid.bars * BAR {
        return Err("Finish the current clip before continuing");
    }
    let edge = source.end();
    let mut adjacent = track
        .clips()
        .iter()
        .enumerate()
        .filter(|(_, c)| c.start() <= edge && c.end() > edge);
    let (index, dest) = adjacent
        .next()
        .ok_or("No adjacent clip · step cursor unchanged")?;
    if adjacent.next().is_some() || dest.start() != edge {
        return Err("Clips overlap at the boundary");
    }
    let next =
        Controller::editable_midi_grid(track, dest).map_err(|_| "Next clip needs editable MIDI")?;
    let window = s.song.ctl.midi_window(dest);
    let tick = window.start;
    let length = s
        .notes
        .gate
        .ticks(s.notes.step_duration.unwrap_or(480))
        .ok_or("Gate needs whole ticks")?;
    let tones = step_tones(s);
    if !next.stamp_fits(&window, tick, length, &tones) {
        return Err("Step cannot fit in the next clip");
    }
    clear_step(s, dest, &next, tick, length, &tones)?;
    Ok((index, tick))
}

pub(super) fn stamp_ready(
    s: &Studio,
    clip: &Clip,
    grid: &rizzdaw_rune::controller::Grid,
    tick: i64,
    length: i64,
    tones: &[u8],
) -> Result<(), &'static str> {
    if !grid.stamp_fits(&s.song.ctl.midi_window(clip), tick, length, tones) {
        return Err("Step cannot fit in the playable clip · check pitch, capacity and duration");
    }
    if let Some((id, at, revision)) = s.notes.carried
        && id == clip.id()
    {
        if at != tick || revision != s.song.ctl.document_revision() {
            return Err("Project changed · position the step cursor again");
        }
        clear_step(s, clip, grid, tick, length, tones)?;
    }
    Ok(())
}

pub(super) fn clear_step(
    s: &Studio,
    dest: &Clip,
    next: &rizzdaw_rune::controller::Grid,
    tick: i64,
    length: i64,
    tones: &[u8],
) -> Result<(), &'static str> {
    let track = &s.song.doc().tracks()[s.track];
    let edge = dest.start();
    if next
        .notes
        .iter()
        .any(|n| tones.contains(&n.key) && n.start < tick + length && n.start + n.duration > tick)
    {
        return Err("Pitch occupied in the next clip · choose another pitch");
    }
    // A third clip beginning inside the proposed step also makes the
    // destination ambiguous. Account for a partial tick at the slipped head.
    let until = s
        .song
        .ctl
        .midi_placement(dest)
        .and_then(|p| p.release_tick(tick, length))
        .ok_or("No playable step at the next clip")?;
    if track
        .clips()
        .iter()
        .any(|c| c.start() > edge && c.start().get() < until)
    {
        return Err("Clips overlap the next step");
    }
    Ok(())
}

// WI-CHAINREST-91 / WI-ROLLBACK-98. Walk occupied spans once in playback
// or reverse order. Reflect both ends for reverse search, so a candidate
// ending exactly at an attack is as free as one starting at a release.
pub(super) fn free_step(
    grid: &rizzdaw_rune::controller::Grid,
    window: std::ops::Range<i64>,
    at: i64,
    advance: i64,
    length: i64,
    tones: &[u8],
    forward: bool,
) -> Option<i64> {
    if !(1..=advance).contains(&length) || !(window.start..=window.end).contains(&at) {
        return None;
    }
    let first = if forward {
        at.checked_add(advance)?
    } else {
        at.checked_sub(advance)?
    };
    if !grid.stamp_fits(&window, first, length, tones) {
        return None;
    }
    // Reflection around zero is its own inverse on the bounded pattern
    // clock: [start,end) becomes [-end,-start). Keep the original phase.
    let reflect = |start: i64| if forward { start } else { -start - length };
    let mut tick = reflect(first);
    let mut occupied: Vec<_> = grid
        .notes
        .iter()
        .filter(|n| tones.contains(&n.key))
        .map(|n| {
            let end = n.start + n.duration;
            if forward {
                (n.start, end)
            } else {
                (-end, -n.start)
            }
        })
        .filter(|&(_, end)| end > tick)
        .collect();
    occupied.sort_unstable();
    for (start, end) in occupied {
        if start >= tick + length {
            break;
        }
        if end > tick {
            let steps = (end - tick - 1) / advance + 1;
            tick = tick.checked_add(steps.checked_mul(advance)?)?;
            if !grid.step_fits(&window, reflect(tick), length) {
                return None;
            }
        }
    }
    Some(reflect(tick))
}

pub(super) fn chain_rest(s: &mut Studio, forward: bool) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(source) = current(s).cloned() else {
        return;
    };
    let at = step_tick(s, &source);
    let carried = s.notes.carried.filter(|&(id, _, _)| id == source.id());
    if carried.is_some_and(|(_, tick, rev)| tick != at || rev != s.song.ctl.document_revision()) {
        s.notice = "Project changed · position the step cursor again".into();
        return;
    }
    let Ok(grid) = Controller::editable_midi_grid(&s.song.doc().tracks()[s.track], &source) else {
        s.notice = "Select editable MIDI first".into();
        return;
    };
    let advance = s.notes.step_duration.unwrap_or(480);
    let Some(length) = s.notes.gate.ticks(advance) else {
        s.notice = "Gate needs whole ticks".into();
        return;
    };
    let tones = step_tones(s);
    let Some(next) = free_step(
        &grid,
        s.song.ctl.midi_window(&source),
        at,
        advance,
        length,
        &tones,
        forward,
    ) else {
        let side = if forward { "later" } else { "earlier" };
        s.notice = format!("No {side} step fits the voicing · cursor unchanged");
        return;
    };
    if carried.is_some()
        && let Err(reason) = clear_step(s, &source, &grid, next, length, &tones)
    {
        s.notice = reason.into();
        return;
    }
    position_step(s, &source, &grid, next);
    s.notes.carried = carried.map(|(id, _, rev)| (id, next, rev));
    let mut vp = viewport(s, &source, &grid);
    vp.reveal_voicing_for(
        grid.bars,
        visible_rows(s),
        next,
        &tones,
        grid.root,
        grid.scale,
        s.notes.fold,
    );
    s.notes.window = Some(vp);
    s.notice = if forward {
        format!("Rest {} ticks · next free step at {next}", next - at)
    } else {
        format!("Back {} ticks · previous free step at {next}", at - next)
    };
}

pub(super) fn carry(s: &mut Studio) {
    match carry_target(s) {
        Ok((index, tick)) => {
            if let Some(hop) =
                neighbor(s, true).filter(|hop| hop.index == index && hop.skipped == 0)
            {
                navigate(s, true, hop, Some(tick));
            } else {
                s.notice = "Resolve the overlapping clips first".into();
            }
        }
        Err(reason) => s.notice = reason.into(),
    }
}

pub(super) fn jump(s: &mut Studio, forward: bool) {
    if let Some(hop) = neighbor(s, forward) {
        navigate(s, forward, hop, None);
    }
}

fn navigate(s: &mut Studio, forward: bool, hop: Hop, carry: Option<i64>) {
    let Hop {
        index,
        skipped,
        gap,
    } = hop;
    let Some(source) = current(s) else { return };
    let Ok(grid) = Controller::midi_grid(source) else {
        return;
    };
    let mut window = viewport(s, source, &grid);
    let track = &s.song.doc().tracks()[s.track];
    let dest = &track.clips()[index];
    let Ok(next) = Controller::editable_midi_grid(track, dest) else {
        return;
    };
    let playable = s.song.ctl.midi_window(dest);
    let end = (next.bars * BAR).min(playable.end);
    let tick = carry.unwrap_or_else(|| step_tick(s, source).clamp(playable.start.min(end), end));
    window.clip = dest.id();
    let rows = visible_rows(s);
    let tones = step_tones(s);
    if tones.iter().any(|&tone| tone > 127) {
        window.reveal_for(
            next.bars,
            rows,
            tick,
            super::step_root(s).clamp(0, 127) as u8,
            next.root,
            next.scale,
            s.notes.fold,
        );
    } else {
        window.reveal_voicing_for(
            next.bars,
            rows,
            tick,
            &tones,
            next.root,
            next.scale,
            s.notes.fold,
        );
    }
    let direction = if forward { "later" } else { "earlier" };
    let distance = if gap < 0 {
        "overlap".to_owned()
    } else if gap == 0 {
        "adjacent".to_owned()
    } else {
        let (n, unit) = if gap % BAR == 0 {
            (gap / BAR, "bar")
        } else if gap % (BAR / 4) == 0 {
            (gap / (BAR / 4), "beat")
        } else {
            (gap, "tick")
        };
        format!("{n} {unit}{} {direction}", if n == 1 { "" } else { "s" })
    };
    let mut notice = format!("{} — {distance}", dest.name());
    if carry.is_some() {
        notice.push_str(&format!(" · step at tick {tick} · Insert to write"));
    }
    if skipped != 0 {
        notice.push_str(&format!(
            " · skipped {skipped} audio or read-only clip{}",
            if skipped == 1 { "" } else { "s" }
        ));
    }
    s.select_clip(s.track, index);
    s.notes.step_cursor = Some((window.clip, tick));
    s.notes.carried = carry.map(|at| (window.clip, at, s.song.ctl.document_revision()));
    s.notes.window = Some(window);
    s.notes.selected = None;
    s.notes.batch.clear();
    s.notes.drag = None;
    s.notes.stroke = None;
    s.notes.create = None;
    s.notice = notice;
}
