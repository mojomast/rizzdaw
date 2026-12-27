// Included in collect::tests::slice_integrity to share the disposable Afterglow fixture.
use super::*;
use rizz_core::edit::TrimEdge;
use rizz_engine::rack::Rack;

#[test]
fn relocated_collection_keeps_trimmed_source_and_slice_independently_editable() -> Result<()> {
    let (folder, mut ctl) = fixture()?;
    let original = &ctl.project().tracks()[0].clips()[0];
    let source = original.id();
    let imported = original.media();
    let input_bytes = fs::read(folder.0.join("break.wav"))?;

    // 120 BPM, 960 PPQ, 48 kHz: keep ticks 480..2400, or frames 12000..60000.
    ctl.trim_clip(source, TrimEdge::Start, 480)?;
    ctl.trim_clip(source, TrimEdge::End, -5280)?;
    let trimmed = ctl.project().tracks()[0].clone();
    assert_eq!(trimmed.clip(source).unwrap().source_offset().get(), 12_000);
    let dest = ctl.add_track("Slices")?;
    let mut rack = Rack::preset("empty").unwrap();
    for pad in &mut rack.pads {
        pad.sound = "slice:1".into();
        pad.gain_db = 0.;
    }
    let hit = ctl.place_sampler_on_track(
        source,
        &rack,
        Some(0),
        std::array::from_fn(|i| i * 3000),
        [false; 16],
        Some((None, 3840)),
        Some(dest),
    )?;
    let before = ctl.project().clone();
    assert_eq!(before.tracks()[0], trimmed);
    let clip = before.track(dest).unwrap().clip(hit).unwrap();
    assert_eq!(clip.start().get(), 3840);
    assert_eq!(clip.source_offset().get(), 0);
    let printed = clip.media();
    assert_ne!(printed, imported);
    let print_bytes = fs::read(before.media()[&printed].path_absolute())?;

    // Collect from disk so a correct in-memory edit cannot mask a broken save.
    let saved = folder.0.join("Song.rizz");
    ctl.save_as(&saved)?;
    drop(ctl);
    let saved_ctl = DocumentController::open(&saved, true)?;
    assert_eq!(saved_ctl.project().tracks(), before.tracks());
    let target = saved_ctl.collect_copy(&folder.0)?;
    drop(saved_ctl);

    let portable = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let moved = portable.path().join("Moved");
    fs::rename(target.parent().unwrap(), &moved)?;
    drop(folder);
    assert!(!saved.parent().unwrap().try_exists()?);
    for media in before.media().values() {
        assert!(!Path::new(media.path_absolute()).try_exists()?);
    }

    let path = moved.join("Song.rizz");
    let mut reopened = DocumentController::open(&path, true)?;
    assert_eq!(reopened.project().tracks(), before.tracks());
    assert_eq!(reopened.project().media().len(), 2);
    for (id, bytes) in [(imported, input_bytes), (printed, print_bytes)] {
        let media = &reopened.project().media()[&id];
        assert!(!Path::new(media.path_absolute()).try_exists()?);
        let MediaLocation::Relative(member) = resolve_verified_media(media, Some(&path))? else {
            bail!("Relocated media {id} did not resolve relatively");
        };
        assert_eq!(member.parent(), Some(moved.join("Song Media").as_path()));
        assert!(fs::read(member)? == bytes, "Changed media bytes for {id}");
    }

    let (input, window) = reopened.sampler_region(source)?;
    let (output, slice) = reopened.sampler_region(hit)?;
    assert_eq!(window, 12_000..60_000);
    assert_eq!(slice, 0..3000);
    // The first pad starts at the trim, not file zero. Skip the edge ramps.
    assert!(
        output.channel(0)[100..2900] == input.channel(0)[12_100..14_900],
        "Printed pad does not match the trimmed source"
    );

    reopened.trim_clip(source, TrimEdge::Start, 96)?;
    assert_eq!(reopened.sampler_region(source)?.1, 14_400..60_000);
    assert_eq!(reopened.sampler_region(hit)?.1, slice);
    reopened.trim_clip(hit, TrimEdge::Start, 24)?;
    assert_eq!(reopened.sampler_region(hit)?.1, 600..3000);
    assert_eq!(reopened.sampler_region(source)?.1, 14_400..60_000);
    assert!(reopened.undo()?);
    assert!(reopened.undo()?);
    assert_eq!(reopened.project().tracks(), before.tracks());
    Ok(())
}
