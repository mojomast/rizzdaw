//! Compatibility probes for projects written by the NL1 desktop host.
//!
//! These are integration probes rather than implementation fixtures: the
//! Forge document is derived from a captured NL1 project, with only its media
//! format metadata rewritten to small checked-in example WAV sources.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use rizz_core::{ProjectId, Track, TrackId, document::Rgb};
use rizz_engine::mix::{self, v2};
use rizz_persist::{Extensions, NoCodec, SaveOptions, container, open_project, save_atomic};
use rizzdaw_rune::controller::Controller;
use serde_json::{Value, json};

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("rune-nl1-{label}-{}", ProjectId::new()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_forge_media(dir: &std::path::Path) -> Result<()> {
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
    for (target, donor) in [
        ("forge-print.wav", "break.wav"),
        ("Bass.wav", "sub.wav"),
        ("forge-nested.wav", "chords.wav"),
        ("Lead.wav", "glass.wav"),
        ("Chords.wav", "break.wav"),
    ] {
        fs::copy(examples.join(donor), dir.join(target))
            .with_context(|| format!("copying {donor}"))?;
    }
    Ok(())
}

fn opaque_json(pass: &rizz_core::Passthrough) -> Value {
    serde_json::from_str(pass.as_json().expect("JSON passthrough")).expect("valid passthrough")
}

#[test]
fn opaque_forge_enable_toggle_is_undoable_and_preserves_wire_shape() -> Result<()> {
    let scratch = Scratch::new("forge-toggle")?;
    let source = scratch.0.join("song.rizz.json");
    fs::write(&source, include_str!("fixtures/nl1-forge-mapped.rizz.json"))?;
    copy_forge_media(&scratch.0)?;

    let mut ctl = Controller::open(&source, true)?;
    let track_id = ctl.project().tracks()[0].id();
    assert!(rizzdaw_rune::controller::forge::has_forge(
        &ctl.project().tracks()[0]
    ));
    assert!(ctl.project().tracks()[0].native_instrument().is_none());
    let original_passthrough = ctl.project().tracks()[0].passthrough().clone();

    let err = ctl
        .start_forge_edit(
            track_id,
            rizzdaw_rune::controller::forge::ForgeEdit::SetMacro {
                index: 0,
                value: 0.5,
            },
        )
        .expect_err("opaque verification failures are not reprintable");
    assert!(
        err.to_string().contains("cannot be reprinted"),
        "unexpected error: {err:#}"
    );
    assert!(!ctl.forge_edit_active());

    ctl.set_forge_enabled(track_id, false)?;
    let disabled = opaque_json(ctl.project().tracks()[0].passthrough());
    assert_eq!(disabled["org.rizzdaw.forge"]["enabled"], false);
    assert_eq!(
        disabled["org.rizzdaw.forge-rack"],
        opaque_json(&original_passthrough)["org.rizzdaw.forge-rack"]
    );

    assert!(ctl.undo()?);
    let enabled = opaque_json(ctl.project().tracks()[0].passthrough());
    assert_eq!(enabled["org.rizzdaw.forge"]["enabled"], true);
    assert!(ctl.redo()?);
    let copy = ctl.save_copy()?;
    let wire_json = container::decode(&fs::read(&copy)?)?;
    let wire: Value = serde_json::from_slice(&wire_json)?;
    assert_eq!(
        wire["project"]["tracks"][0]["org.rizzdaw.forge"]["enabled"],
        false
    );
    assert!(
        wire["project"]["tracks"][0]
            .get("org.rizzdaw.forge-rack")
            .is_some(),
        "toggle rewrites only the opaque enabled flag"
    );
    Ok(())
}

#[test]
fn forge_modulation_and_unknown_extensions_survive_a_rune_save_copy() -> Result<()> {
    let scratch = Scratch::new("forge")?;
    let source = scratch.0.join("song.rizz.json");
    fs::write(&source, include_str!("fixtures/nl1-forge-mapped.rizz.json"))?;
    copy_forge_media(&scratch.0)?;

    let ctl = Controller::open(&source, true)?;
    let before_doc = ctl.project().clone();
    let before_track = before_doc.tracks()[0].clone();
    let before_clip = before_track.clips()[0].clone();

    // Trusted verification is deliberately conservative. This captured file's
    // print media were replaced by small donor WAVs, so exact verification must
    // fail and persistence keeps the whole native slot opaque rather than
    // lifting it into a typed NativeInstrumentSlot.
    assert!(before_track.native_instrument().is_none());

    let track_opaque = opaque_json(before_track.passthrough());
    let forge = &track_opaque["org.rizzdaw.forge"];
    assert_eq!(forge["version"], 1);
    assert_eq!(forge["enabled"], true);
    assert_eq!(forge["id"], "4b947a73-8147-4453-bd51-649d6430f8f1");
    assert_eq!(forge["patch"]["set"]["filter1.cutoff"], 0.534);
    assert_eq!(forge["patch"]["route"][0]["dest"], "filter1.cutoff");
    assert_eq!(
        track_opaque["org.rizzdaw.forge-rack"]["mappings"][0]["target"],
        "forge.filter1.cutoff"
    );
    assert_eq!(
        track_opaque["org.rizzdaw.music-rack"]["chains"][0]["tone"],
        "Silk"
    );
    assert_eq!(
        track_opaque["org.rizzdaw.rack-macro-lanes"]["lanes"][0]["target"],
        "rack.macro.1"
    );
    assert_eq!(track_opaque["org.example.unknown-track"]["number"], 7);

    let clip_opaque = opaque_json(before_clip.passthrough());
    assert_eq!(clip_opaque["org.rizzdaw.forge-score"]["version"], 1);
    assert_eq!(
        clip_opaque["org.rizzdaw.forge-score"]["clips"][0]["passthrough"]["org.rizzdaw.pattern"]["midi"]
            ["bars"],
        8
    );
    assert_eq!(clip_opaque["org.example.unknown-clip"][1]["ok"], true);

    let document_opaque = opaque_json(before_doc.passthrough());
    assert_eq!(
        document_opaque["extensions"]["org.example.unknown-project"]["probe"][2],
        "keep"
    );

    let copy = ctl.save_copy()?;
    assert_ne!(copy, source);
    assert!(copy.extension().is_some_and(|ext| ext == "rizz"));

    // Check the emitted wire representation directly, not only the reopened
    // model. Value equality ignores object key order but preserves arrays,
    // numbers, strings and nested payload shape exactly.
    let wire_json = container::decode(&fs::read(&copy)?)?;
    let wire: Value = serde_json::from_slice(&wire_json)?;
    let wire_track = &wire["project"]["tracks"][0];
    assert_eq!(wire_track["org.rizzdaw.forge"], *forge);
    assert_eq!(
        wire_track["org.rizzdaw.forge-rack"],
        track_opaque["org.rizzdaw.forge-rack"]
    );
    assert_eq!(
        wire_track["org.rizzdaw.music-rack"],
        track_opaque["org.rizzdaw.music-rack"]
    );
    assert_eq!(
        wire_track["org.rizzdaw.rack-macro-lanes"],
        track_opaque["org.rizzdaw.rack-macro-lanes"]
    );
    assert_eq!(
        wire_track["org.example.unknown-track"],
        track_opaque["org.example.unknown-track"]
    );
    assert_eq!(
        wire_track["clips"][0]["org.rizzdaw.forge-score"],
        clip_opaque["org.rizzdaw.forge-score"]
    );
    assert_eq!(
        wire_track["clips"][0]["org.example.unknown-clip"],
        clip_opaque["org.example.unknown-clip"]
    );
    assert_eq!(
        wire["project"]["extensions"]["org.example.unknown-project"],
        document_opaque["extensions"]["org.example.unknown-project"]
    );

    let reopened = Controller::open(&copy, true)?;
    assert!(reopened.project().tracks()[0].native_instrument().is_none());
    assert_eq!(reopened.project().passthrough(), before_doc.passthrough());
    assert_eq!(
        reopened.project().tracks()[0].passthrough(),
        before_track.passthrough()
    );
    assert_eq!(
        reopened.project().tracks()[0].clips()[0].passthrough(),
        before_clip.passthrough()
    );
    assert_eq!(reopened.project().media().len(), before_doc.media().len());
    Ok(())
}

fn plain_track(name: &str, rgb: Rgb) -> Track {
    Track::new(TrackId::new(), name, rgb)
}

#[test]
fn routing_v2_eight_sends_returns_and_duck_survive_a_rune_save_copy() -> Result<()> {
    let scratch = Scratch::new("routing")?;
    let blank = scratch.0.join("blank.rizz");
    let blank = Controller::create(&blank)?;
    let loaded = open_project(&blank, &NoCodec)?;

    let source = loaded.document.tracks()[0].as_ref().clone();
    let key = plain_track("Duck key", Rgb::new(240, 180, 80));
    let key_id = key.id();
    let returns: Vec<_> = (1..=8)
        .map(|i| plain_track(&format!("Return {i}"), Rgb::new(80, 140 + i, 220)))
        .collect();
    let sends: Vec<_> = returns
        .iter()
        .enumerate()
        .map(|(i, track)| v2::Send {
            target: track.id(),
            db: -18.0 + i as f32,
            tap: if i % 2 == 0 {
                v2::Tap::PreFader
            } else {
                v2::Tap::PostFader
            },
        })
        .collect();

    let source_patch = v2::Patch {
        sends,
        duck_from: Some(key_id),
        duck: v2::Duck {
            amount_db: 12.0,
            attack_ms: 3.5,
            release_ms: 220.0,
            full_depth_dbfs: -10.0,
            key_tap: v2::Tap::PreFader,
        },
        ..v2::Patch::default()
    };
    let source = source_patch.apply(&source).map_err(anyhow::Error::msg)?;
    let mut tracks = vec![Arc::new(source), Arc::new(key)];
    for track in returns {
        let patch = v2::Patch {
            role: v2::Role::Return,
            ..v2::Patch::default()
        };
        tracks.push(Arc::new(patch.apply(&track).map_err(anyhow::Error::msg)?));
    }
    let doc = loaded.document.as_ref().clone().with_tracks(tracks);
    let routed = scratch.0.join("routing-v2.rizz");
    save_atomic(
        &routed,
        &doc,
        &Extensions::default(),
        &NoCodec,
        &SaveOptions::default(),
    )?;

    let ctl = Controller::open(&routed, true)?;
    let before_track = ctl.project().tracks()[0].clone();
    let before_patch = v2::Patch::read(&before_track).map_err(anyhow::Error::msg)?;
    assert_eq!(before_patch.version, 2);
    assert_eq!(before_patch.sends.len(), v2::MAX_SENDS);
    assert_eq!(before_patch.duck_from, Some(key_id));
    assert_eq!(before_patch.duck.attack_ms, 3.5);
    assert_eq!(before_patch.duck.release_ms, 220.0);
    assert_eq!(before_patch.duck.key_tap, v2::Tap::PreFader);
    assert!(
        ctl.project()
            .tracks()
            .iter()
            .skip(2)
            .map(|t| v2::Patch::read(t).map_err(anyhow::Error::msg))
            .collect::<Result<Vec<_>>>()?
            .iter()
            .all(|p| p.role == v2::Role::Return)
    );

    // The legacy v1 reader intentionally refuses v2 rather than silently
    // dropping all but one send; this is the compatibility boundary.
    let legacy_error = mix::Patch::read(&before_track).expect_err("v2 is not v1");
    assert!(legacy_error.contains("Routing version 2"));

    let before_wire: Value = serde_json::from_slice(&container::decode(&fs::read(&routed)?)?)?;
    let copy = ctl.save_copy()?;
    let after_wire: Value = serde_json::from_slice(&container::decode(&fs::read(&copy)?)?)?;
    assert_eq!(
        after_wire["project"]["tracks"][0]["org.rizzdaw.mix"],
        before_wire["project"]["tracks"][0]["org.rizzdaw.mix"]
    );
    assert_eq!(
        after_wire["project"]["tracks"][0]["org.rizzdaw.mix"]["sends"]
            .as_array()
            .map(Vec::len),
        Some(v2::MAX_SENDS)
    );

    let reopened = Controller::open(&copy, true)?;
    let after_patch =
        v2::Patch::read(&reopened.project().tracks()[0]).map_err(anyhow::Error::msg)?;
    assert_eq!(after_patch, before_patch);
    assert_eq!(
        reopened.project().tracks()[0].passthrough(),
        before_track.passthrough()
    );
    Ok(())
}

#[test]
fn routing_v1_examples_keep_legacy_wire_shape_and_reader_behavior() -> Result<()> {
    let scratch = Scratch::new("routing-v1")?;
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
    for entry in fs::read_dir(&example)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            fs::copy(entry.path(), scratch.0.join(entry.file_name()))?;
        }
    }
    let source = scratch.0.join("Afterglow-Mix.rizz.json");
    let before_wire: Value = serde_json::from_str(&fs::read_to_string(&source)?)?;

    let ctl = Controller::open(&source, true)?;
    let chords = ctl.project().tracks()[2].clone();
    let legacy = mix::Patch::read(&chords).map_err(anyhow::Error::msg)?;
    assert_eq!(legacy.version, 1);
    assert!(legacy.send.is_some());
    assert_eq!(legacy.send_db, -9.0);
    assert_eq!(legacy.volume.len(), 4);
    let promoted = v2::Patch::read(&chords).map_err(anyhow::Error::msg)?;
    assert_eq!(promoted.version, 2);
    assert_eq!(promoted.sends.len(), 1);
    assert_eq!(promoted.sends[0].tap, v2::Tap::PostFader);

    let copy = ctl.save_copy()?;
    let after_wire: Value = serde_json::from_slice(&container::decode(&fs::read(&copy)?)?)?;
    let before_tracks = before_wire["project"]["tracks"].as_array().unwrap();
    let after_tracks = after_wire["project"]["tracks"].as_array().unwrap();
    assert_eq!(before_tracks.len(), after_tracks.len());
    for (before, after) in before_tracks.iter().zip(after_tracks) {
        assert_eq!(after["org.rizzdaw.mix"], before["org.rizzdaw.mix"]);
    }

    let reopened = Controller::open(&copy, true)?;
    for (before, after) in ctl
        .project()
        .tracks()
        .iter()
        .zip(reopened.project().tracks())
    {
        assert_eq!(after.passthrough(), before.passthrough());
    }
    Ok(())
}

#[test]
fn k5_midi_fx_track_record_is_preserved_but_not_applied_by_rune() -> Result<()> {
    let scratch = Scratch::new("midi-fx")?;
    let source = Controller::create(&scratch.0.join("Song.rizz"))?;
    let mut ctl = Controller::open(&source, true)?;
    let track = ctl.add_forge_track("Gold Finch")?;
    let index = ctl
        .project()
        .tracks()
        .iter()
        .position(|candidate| candidate.id() == track)
        .context("missing Forge track index")?;
    let clip = ctl
        .project()
        .track(track)
        .context("missing Forge track")?
        .clips()[0]
        .clone();
    ctl.insert_note(&clip, 0, 60, 240, 100)?;
    let copy = ctl.save_copy()?;
    let mut wire: Value = serde_json::from_slice(&container::decode(&fs::read(copy)?)?)?;
    let chain = json!({"version":1,"effects":[{"type":"chord","intervals":[7]}]});
    wire["project"]["tracks"][index]["org.rizzdaw.midi-fx"] = chain.clone();
    let legacy = scratch.0.join("Legacy Midi FX.rizz.json");
    fs::write(&legacy, serde_json::to_vec(&wire)?)?;

    let reopened = Controller::open(&legacy, true)?;
    let reopened_track = reopened.project().track(track).context("reopened Forge track")?;
    assert_eq!(
        opaque_json(reopened_track.passthrough())["org.rizzdaw.midi-fx"],
        chain
    );
    // K5 applied the chain at plan compile time (C4 plus a fifth). Current
    // Rune has no MIDI FX reader: the clip still contains only the written C4.
    let sources = reopened.forge_midi_sources(track)?;
    assert_eq!(sources.len(), 1);
    let grid = Controller::midi_grid(&sources[0])?;
    assert_eq!(grid.notes.len(), 1);
    assert_eq!(grid.notes[0].key, 60);

    let saved = reopened.save_copy()?;
    let saved_wire: Value = serde_json::from_slice(&container::decode(&fs::read(saved)?)?)?;
    assert_eq!(
        saved_wire["project"]["tracks"][index]["org.rizzdaw.midi-fx"],
        chain
    );

    // K5 persistence rejected unknown versions and ambiguous or oversized
    // records at admission. Rune treats the key as opaque metadata and opens it.
    let future_record = json!({"version":2,"effects":[]});
    wire["project"]["tracks"][index]["org.rizzdaw.midi-fx"] = future_record.clone();
    let future = scratch.0.join("Future Midi FX.rizz.json");
    fs::write(&future, serde_json::to_vec(&wire)?)?;
    let opened = Controller::open(&future, true)?;
    let opened_track = opened.project().track(track).context("future Forge track")?;
    assert_eq!(
        opaque_json(opened_track.passthrough())["org.rizzdaw.midi-fx"],
        future_record
    );
    Ok(())
}
