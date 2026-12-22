//! Arrange owns selection. Even a resident waveform is only a candidate:
//! every choice goes through the same explicit, verified clip request.
use super::{
    Capture, Origin, Studio, Tokens, button, button_tx, load, project, reference, request_clip,
};
use crate::design::{CAPTION, LABEL, SECTION};
use rune::{El, ScrollSpec, col, row, text};

fn example(t: Tokens) -> El {
    button(
        t,
        "grain-reference",
        "F19 · silent",
        "Show the silent F19 waveform example",
        124.,
        reference,
    )
    .help("Static snapshot only. Replaces the current crop and texture without playing audio.")
    .press_on_return()
}

fn selected(s: &Studio, t: Tokens, audio: Option<&rizz_core::Clip>) -> El {
    let id = audio.map(|c| c.id());
    button(
        t,
        "grain-selected-clip",
        "Selected clip",
        "Verify and load the selected audio clip",
        124.,
        move |s| {
            if id.is_some() && id == s.selected().map(|c| c.id()) {
                request_clip(s);
            }
        },
    )
    .press_on_return()
    .disabled(id.is_none() || s.grain_panel.loader.waiting())
}

pub(super) fn bar(s: &Studio, t: Tokens, c: &Capture) -> El {
    row()
        .gap(6.)
        .child(
            button(
                t,
                "grain-sources",
                "Sources…",
                "Close this preview and choose another source",
                124.,
                load,
            )
            .help("Discard this crop and texture to choose project audio or import a file.")
            .press_on_return(),
        )
        .child(match c.origin {
            Origin::Reference { .. } => {
                selected(s, t, s.selected().filter(|c| !project::generated(c)))
            }
            Origin::Clip { .. } => example(t),
        })
}

pub(super) fn chooser(s: &Studio, t: Tokens, w: f32, h: f32) -> El {
    let width = (w - 24.).clamp(256., 736.);
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    let selected_id = s.selected().map(|c| c.id());
    let audio = s.selected().filter(|c| !project::generated(c));
    let has_track = s.song.doc().tracks().get(s.track).is_some();
    let selection = match audio {
        None if selected_id.is_some() => {
            "Pattern selected · choose recorded or imported audio".into()
        }
        Some(clip) => format!(
            "Selected · {} · clip {} · {}",
            s.song.doc().tracks()[s.track].name(),
            s.clip + 1,
            clip.name()
        ),
        None => "No audio clip selected".into(),
    };
    let note = |v: &str| {
        text(v.to_owned())
            .font(CAPTION)
            .color(t.secondary)
            .w(width)
            .wrap()
    };
    let import = button_tx(
        t,
        "grain-import",
        "Import audio…",
        "Import audio at the playhead on the selected track",
        124.,
        crate::browser::import::open,
    )
    .press_on_return()
    .help(
        "Choose a WAV, FLAC or MP3 in Files or paste its path. Then press Selected clip in Grains.",
    )
    .disabled(!has_track || s.grain_panel.loader.waiting() || s.song.ctl.browser_import_active());
    // Keep held clicks from transferring to a replacement project or selection.
    let mut body = col()
        .gap(7.)
        .w(width)
        .key(format!(
            "grain-choices-{session}-{revision}-{}-{selected_id:?}", s.track
        ))
        .child(text("Grains · Choose a source").font(SECTION).color(t.text))
        .child(
            text(selection.clone())
                .font(LABEL)
                .color(t.accent)
                .w(width)
                .truncate()
                .help(selection),
        )
        .child(row().gap(6.).child(selected(s, t, audio)).child(import))
        .child(note(s.grain_panel.loader.status()).key("grain-source-status"))
        .child(note(if has_track {
            "Import WAV, FLAC or MP3 at the playhead on the selected track, then press Selected clip."
        } else {
            "Add or select an audio track in Arrange before importing."
        }));
    // A bounded set of shortcuts; the full arrangement remains selectable.
    let candidates = s
        .song
        .doc()
        .tracks()
        .iter()
        .enumerate()
        .flat_map(|(ti, track)| {
            track
                .clips()
                .iter()
                .enumerate()
                .map(move |(ci, c)| (ti, ci, track, c))
        })
        .take(64)
        .filter(|(_, _, _, clip)| {
            Some(clip.id()) != selected_id && s.song.peaks.contains_key(&clip.media())
        })
        .take(8)
        .filter(|(_, _, _, clip)| !project::generated(clip))
        .take(3);
    for (ti, ci, track, clip) in candidates {
        let id = clip.id();
        let face = format!(
            "Load · {} · clip {} · {}",
            track.name(),
            ci + 1,
            clip.name()
        );
        let pick = button(
            t,
            &format!("grain-project-{ti}-{ci}"),
            &face,
            &face,
            width,
            move |s| {
                if session == s.session_id
                    && revision == s.song.ctl.document_revision()
                    && s.song
                        .doc()
                        .tracks()
                        .get(ti)
                        .and_then(|tr| tr.clips().get(ci))
                        .is_some_and(|c| c.id() == id)
                {
                    s.select_clip(ti, ci);
                    s.reveal_track();
                    request_clip(s);
                }
            },
        )
        .press_on_return()
        .help(format!("Select in Arrange and verify · {face}"));
        body = body.child(pick);
    }
    #[cfg(feature = "manifold-experimental")]
    let body = body.child(note("Prepare keys, then tap a note. Save/load stores texture locally. Print WAV adds a track; Ctrl+S saves the project."));
    #[cfg(not(feature = "manifold-experimental"))]
    let body = body.child(note("Waveform preview only in this build."));
    col()
        .key("grain-panel")
        .size(w, h)
        .fill(t.panel)
        .padding(12.)
        .scroll(ScrollSpec::default())
        .child(body.child(example(t)))
}
