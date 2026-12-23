//! Isolated CP4c compatibility witness. This reader has no recipe implementation.
use anyhow::{Context, Result, ensure};
use rizzdaw_rune::controller::Controller;
use std::path::PathBuf;

fn main() -> Result<()> {
    let input = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .context("missing generated fixture")?,
    );
    let needle = std::env::args()
        .nth(2)
        .context("missing opaque field name")?;
    ensure!(!needle.is_empty());
    let mut source = Controller::open(&input, true)?;
    let before = source.project().clone();
    let track = before.tracks().first().context("missing track")?;
    source.set_mute(track.id(), !track.mute())?;
    let saved = source.save_copy_to(input.with_file_name("LegacyResave.rizz"))?;
    let reopened = Controller::open(&saved, true)?;
    ensure!(reopened.project().tracks()[0].mute() != track.mute());
    let mut count = 0;
    for track in before.tracks() {
        for clip in track.clips() {
            let Some(text) = clip.passthrough().as_json() else {
                continue;
            };
            let foreign: serde_json::Value = serde_json::from_str(text)?;
            if foreign.get(&needle).is_none() {
                continue;
            }
            let peer = reopened
                .project()
                .track(track.id())
                .context("missing track")?
                .clip(clip.id())
                .context("missing clip")?;
            let after: serde_json::Value =
                serde_json::from_str(peer.passthrough().as_json().context("lost fields")?)?;
            ensure!(foreign == after, "opaque fields changed");
            ensure!(peer.media() == clip.media());
            let original = source.native_audio(clip.media()).context("missing audio")?;
            let current = reopened
                .native_audio(peer.media())
                .context("offline after resave")?;
            ensure!(original == current, "changed PCM");
            count += 1;
        }
    }
    ensure!(count > 0, "fixture did not exercise opaque data");
    println!("verified opaque clips and PCM after legacy edit: {count}");
    Ok(())
}
