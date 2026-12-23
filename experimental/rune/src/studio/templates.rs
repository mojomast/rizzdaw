//! Project templates: named starting configurations instantiated through the
//! public controller API — no persistence or engine changes.
//!
//! Research notes: FL ships genre/minimal/utility templates; Logic asks
//! tempo and track details in the chooser; REAPER and Ableton treat templates
//! as ordinary projects. Templates here are code-defined because tempo is a
//! document property: instantiating means creating the document with the
//! template's tempo and track layout, then saving — exactly what a musician
//! could do by hand, without inventing engine features the document model
//! does not support (time signature and musical key are intentionally absent:
//! the core document has neither).

use rizz_core::document::Rgb;

pub struct TemplateSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub tempo: f64,
    /// Track names and colors. The first replaces the default "Audio 1"
    /// track that `Controller::create` always starts with.
    pub tracks: &'static [(&'static str, (u8, u8, u8))],
}

const TEAL: (u8, u8, u8) = (94, 206, 202);
const AMBER: (u8, u8, u8) = (232, 181, 88);
const ROSE: (u8, u8, u8) = (226, 110, 140);
const VIOLET: (u8, u8, u8) = (158, 128, 222);
const LEAF: (u8, u8, u8) = (128, 196, 122);
const SKY: (u8, u8, u8) = (110, 170, 232);

pub const EMPTY: TemplateSpec = TemplateSpec {
    id: "empty",
    name: "Empty project",
    description: "One empty audio track — a blank page.",
    tempo: 120.0,
    tracks: &[("Audio 1", TEAL)],
};

pub const TEMPLATES: &[TemplateSpec] = &[
    EMPTY,
    TemplateSpec {
        id: "electronic",
        name: "Electronic production",
        description: "Drums, bass, lead and texture audio tracks at 124 BPM.",
        tempo: 124.0,
        tracks: &[
            ("Drums", AMBER),
            ("Bass", VIOLET),
            ("Lead", SKY),
            ("Texture", TEAL),
        ],
    },
    TemplateSpec {
        id: "hiphop",
        name: "Hip-hop / beats",
        description: "Drums, samples and bass audio tracks at 90 BPM.",
        tempo: 90.0,
        tracks: &[("Drums", AMBER), ("Samples", ROSE), ("Bass", VIOLET)],
    },
    TemplateSpec {
        id: "recording",
        name: "Recording session",
        description: "Four audio tracks ready to arm at 100 BPM.",
        tempo: 100.0,
        tracks: &[
            ("Vocals", ROSE),
            ("Guitar", AMBER),
            ("Keys", SKY),
            ("Room", LEAF),
        ],
    },
    TemplateSpec {
        id: "songwriting",
        name: "Songwriting",
        description: "Keys and vocal scratch audio tracks at 110 BPM.",
        tempo: 110.0,
        tracks: &[("Keys", SKY), ("Vocal scratch", ROSE)],
    },
    TemplateSpec {
        id: "sounddesign",
        name: "Sound design",
        description: "Synth, resample and texture audio tracks at 120 BPM.",
        tempo: 120.0,
        tracks: &[("Synth", VIOLET), ("Resample", AMBER), ("Texture", TEAL)],
    },
];

pub fn by_id(id: &str) -> Option<&'static TemplateSpec> {
    TEMPLATES.iter().find(|t| t.id == id)
}

fn rgb((r, g, b): (u8, u8, u8)) -> Rgb {
    Rgb::new(r, g, b)
}

/// Apply a template to a freshly created project through the same edit
/// commands a musician would use: rename/recolor the default track, add the
/// remaining tracks, set the tempo. Errors surface to the caller — a partial
/// application still leaves a valid project.
pub fn apply(ctl: &mut crate::Controller, spec: &TemplateSpec) -> anyhow::Result<()> {
    let first = ctl.project().tracks().first().map(|t| t.id());
    if let Some((first_id, &(name, color))) = first.zip(spec.tracks.first()) {
        ctl.rename_track(first_id, name)?;
        ctl.set_track_color(first_id, rgb(color))?;
    }
    for &(name, color) in spec.tracks.iter().skip(1) {
        let id = ctl.add_track(name)?;
        ctl.set_track_color(id, rgb(color))?;
    }
    ctl.set_tempo(spec.tempo)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_templates_have_tracks_and_valid_tempo() {
        for t in TEMPLATES {
            assert!(!t.tracks.is_empty(), "{}", t.id);
            assert!((20.0..=999.0).contains(&t.tempo), "{}", t.id);
            assert!(!t.description.is_empty(), "{}", t.id);
        }
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = TEMPLATES.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TEMPLATES.len());
    }

    #[test]
    fn empty_is_first_and_lookupable() {
        assert_eq!(TEMPLATES[0].id, "empty");
        assert!(by_id("electronic").is_some());
        assert!(by_id("nonexistent").is_none());
    }

    #[test]
    fn applied_templates_match_declared_tracks_and_tempo() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        for spec in TEMPLATES {
            let path = dir.path().join(format!("{}.rizz", spec.id));
            let path = crate::Controller::create(&path)?;
            let mut ctl = crate::Controller::open(path, true)?;
            apply(&mut ctl, spec)?;
            let doc = ctl.project();
            let names: Vec<&str> = doc.tracks().iter().map(|track| track.name()).collect();
            let expected: Vec<&str> = spec.tracks.iter().map(|(name, _)| *name).collect();
            assert_eq!(names, expected, "{}", spec.id);
            assert_eq!(doc.tempo().get(), spec.tempo, "{}", spec.id);
            assert!(
                doc.tracks().iter().all(|track| track.clips().is_empty()),
                "{} must create empty tracks only",
                spec.id
            );
            assert!(
                spec.description.contains("audio track"),
                "{} description overstates the template: {}",
                spec.id,
                spec.description
            );
        }
        Ok(())
    }
}
