//! Clip-free factory instruments for Sounds. The first take, if any, is a
//! separate user edit. Only a freshly staged track may skip clip assignment.

use super::*;

impl DocumentController {
    /// Append a playable Forge track without creating a phrase or backing media.
    pub fn add_live_forge_track(&mut self, preset: &str) -> Result<TrackId> {
        self.ensure_midi_batch_ready()?;
        ensure!(
            !self.forge_edit_active(),
            "Another Forge print is still rendering"
        );
        let slot = factory_slot(preset)?;
        let id = TrackId::new();
        let staged = apply(
            self.project(),
            &EditCommand::AddTrack {
                id,
                name: unique_name(self.project(), None, preset),
                color: rizz_core::Rgb::new(84, 196, 180),
                index: None,
            },
        )?;
        let edited = factory_rack(&staged, id, &slot.patch_json)?;
        self.commit_live_named(
            edited,
            id,
            slot,
            format!("Add Forge track {preset}"),
            NameEdit::Create(preset),
        )?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::monitor::{BLOCK, Input, Voice};

    #[test]
    fn clipless_bass_is_one_edit_and_plays_after_reopen() -> Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut ctl = DocumentController::welcome_blank(&dir.path().join("Blank.rizz"), true)?;
        let blank = ctl.project().clone();
        let id = ctl.add_live_forge_track("Ballast")?;
        let added = ctl.project().clone();
        assert_eq!(added.tracks().len(), blank.tracks().len() + 1);
        assert!(Arc::ptr_eq(&added.tracks()[0], &blank.tracks()[0]));
        assert_eq!(added.media(), blank.media());
        let track = added.track(id).unwrap();
        assert!(track.clips().is_empty() && live_midi(track));
        let slot = track.native_instrument().unwrap();
        assert!(slot.enabled && !ctl.forge_edit_active());
        assert_eq!(patch_preset(&slot.patch_json).as_deref(), Some("Ballast"));
        assert_eq!(ctl.history.undo_len(), 1);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &blank));
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &added));

        let path = dir.path().join("Bass.rizz");
        ctl.save_as(&path)?;
        drop(ctl);
        let reopened = DocumentController::open(path, true)?;
        let doc = reopened.project();
        let owner = doc.track(id).unwrap();
        assert_eq!(owner.native_instrument(), Some(slot));
        assert_eq!(owner.name(), "Ballast");
        assert!(doc.media().is_empty() && reopened.forge_midi_sources(id)?.is_empty());
        assert_eq!(reopened.audio.plan.device_available(slot.id), Some(true));

        // Exercise the same track-following voice as the keyboard, with a
        // transient key press only. No project or transport events are needed.
        let mut voice =
            Voice::prepare_following(owner, reopened.render_rate(), BLOCK, doc.tempo().get())?;
        let (mut left, mut right) = ([0.; 1024], [0.; 1024]);
        let press = Input::NoteOn {
            sample: 0,
            channel: 0,
            pitch: 36,
            note_id: 1,
            velocity: 0.8,
        };
        voice
            .process_following(&[press], &[-1; 1024], 0, &mut left, &mut right)
            .unwrap();
        assert!(left.iter().chain(&right).any(|x| x.abs() > 1e-5));
        Ok(())
    }

    #[test]
    fn clipless_creation_rejections_preserve_the_snapshot() -> Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut ctl = DocumentController::welcome_blank(&dir.path().join("Blank.rizz"), true)?;
        let blank = ctl.project().clone();
        assert!(ctl.add_live_forge_track("Unknown preset").is_err());
        ctl.begin_gesture("Unrelated control");
        assert!(ctl.add_live_forge_track("Ballast").is_err());
        ctl.end_gesture();
        assert!(Arc::ptr_eq(ctl.project(), &blank));
        assert_eq!(ctl.history.undo_len(), 0);
        Ok(())
    }
}
