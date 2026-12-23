//! Diatonic progression placement using the existing chord stamp shapes.
//! One action writes four chords in a single undoable edit; every slot is
//! validated before the controller publishes anything.
use super::*;

pub(super) const BUTTON: &str = "notes-progression";
const DEGREES: [i32; 4] = [1, 5, 6, 4];

struct Plan {
    tick: i64,
    advance: i64,
    duration: i64,
    velocity: u8,
    chords: Vec<Vec<u8>>,
}

fn mode(scale: Scale) -> Result<scale::Scale, String> {
    match scale {
        Scale::Chromatic | Scale::Major => Ok(scale::Scale::Major),
        Scale::Minor => Ok(scale::Scale::NaturalMinor),
        Scale::Dorian => Err(
            "Diatonic progression supports Major and Minor keys only; Dorian has no major or minor triad on degree 6".into(),
        ),
        Scale::Pentatonic => {
            Err("Diatonic progression needs a seven-note key · choose Major or Minor".into())
        }
    }
}

fn voicing(
    grid: &rizzdaw_rune::controller::Grid,
    mode: scale::Scale,
    degree: i32,
    octave: i32,
    inversion: u8,
) -> Result<Vec<u8>, String> {
    let key = |offset: i32| {
        scale::degree_to_key(grid.root, mode, degree + offset, octave)
            .ok_or_else(|| format!("Progression degree {degree} is outside MIDI range"))
    };
    let (root, third, fifth) = (key(0)?, key(2)?, key(4)?);
    let stamp = match (
        i16::from(third) - i16::from(root),
        i16::from(fifth) - i16::from(root),
    ) {
        (4, 7) => Stamp::Major,
        (3, 7) => Stamp::Minor,
        _ => {
            return Err(format!(
                "Degree {degree} has no major or minor chord stamp · choose another key"
            ));
        }
    };
    stamp
        .intervals(stamp.clamp_inversion(inversion))
        .map(|interval| {
            let key = i16::from(root) + i16::from(interval);
            u8::try_from(key).map_err(|_| format!("Progression degree {degree} exceeds MIDI range"))
        })
        .collect::<Result<Vec<u8>, String>>()
}

fn plan(s: &Studio) -> Result<Plan, String> {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        return Err("Finish the note gesture first".into());
    }
    let source = current(s).ok_or_else(|| "Select editable MIDI first".to_string())?;
    let track = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .ok_or_else(|| "Select a track".to_string())?;
    let grid = Controller::editable_midi_grid(track, source).map_err(|err| err.to_string())?;
    let advance = s.notes.step_duration.unwrap_or(480);
    let duration = s
        .notes
        .gate
        .ticks(advance)
        .ok_or_else(|| "Gate needs whole ticks · nothing written".to_string())?;
    let velocity = s.notes.new_velocity.unwrap_or(96);
    if !(1..=127).contains(&velocity) {
        return Err("Invalid velocity".into());
    }
    let key_scale = mode(grid.scale)?;
    let octave = i32::from(super::step_root(s).div_euclid(12)) - 1;
    let mut chords = Vec::with_capacity(DEGREES.len());
    for &degree in &DEGREES {
        chords.push(voicing(
            &grid,
            key_scale,
            degree,
            octave,
            s.notes.inversion,
        )?);
    }
    let tick = step_tick(s, source);
    let window = s.song.ctl.midi_window(source);
    if !grid.progression_fits(&window, tick, advance, duration, &chords) {
        return Err("Progression does not fit inside the clip · nothing written".into());
    }
    if let Some((id, at, revision)) = s.notes.carried
        && id == source.id()
    {
        if at != tick || revision != s.song.ctl.document_revision() {
            return Err("Project changed · position the step cursor again".into());
        }
        navigation::clear_step(s, source, &grid, tick, duration, &chords[0])
            .map_err(str::to_owned)?;
    }
    Ok(Plan {
        tick,
        advance,
        duration,
        velocity,
        chords,
    })
}

pub(super) fn ready(s: &Studio) -> bool {
    plan(s).is_ok()
}

pub(super) fn place(s: &mut Studio) {
    let plan = match plan(s) {
        Ok(plan) => plan,
        Err(reason) => {
            s.notice = reason;
            return;
        }
    };
    let Some(source) = current(s).cloned() else {
        return;
    };
    s.run(|ctl| {
        ctl.insert_progression(
            &source,
            plan.tick,
            plan.advance,
            &plan.chords,
            plan.duration,
            plan.velocity,
        )
    });
    if !s.notice.is_empty() {
        return;
    }
    let count = plan.chords.len() as i64;
    let notes: usize = plan.chords.iter().map(Vec::len).sum();
    let Some(updated) = current(s).cloned() else {
        return;
    };
    let Ok(grid) = Controller::midi_grid(&updated) else {
        return;
    };
    position_step(s, &updated, &grid, plan.tick + plan.advance * count);
    s.notice = format!(
        "Placed {count} diatonic chords 1-5-6-4 at tick {} · {notes} notes",
        plan.tick
    );
}
