use super::*;
use rizz_core::{
    BuiltinKind, Clip, ClipId, DeviceId, DeviceKind, DeviceSlot, Document, MasterBus, MediaId,
    MediaRef, Passthrough, ProjectId, ProjectMeta, Rgb, Track,
};
use rizz_engine::mix::{Patch, Point, Role};
use rizz_persist::{Extensions, encode_rizz};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

const SYNTH: TrackId = TrackId::from_u128(1);
const RETURN: TrackId = TrackId::from_u128(2);
const PULSE: TrackId = TrackId::from_u128(3);

#[test]
fn rejects_fault_silence_during_preroll() {
    use rizz_engine::{
        DspProcessorFactory, EngineConfig, MediaBuffer, MediaProvider, NoPlugins, compile,
    };
    struct Broken;
    impl MediaBuffer for Broken {
        fn channel_count(&self) -> usize {
            1
        }
        fn frames(&self) -> usize {
            96000
        }
        fn channel(&self, _: usize) -> &[f32] {
            panic!("injected media fault")
        }
    }
    impl MediaProvider for Broken {
        fn decoded(&self, _: &MediaRef, _: u32) -> Option<Arc<dyn MediaBuffer>> {
            Some(Arc::new(Broken))
        }
    }
    let f = Fixture::new();
    let pulse = (**f.doc.track(PULSE).unwrap()).clone().with_mute(false);
    let doc = f.doc.clone().with_tracks(vec![Arc::new(pulse)]);
    let plan = compile(
        &doc,
        &Broken,
        &DspProcessorFactory,
        &NoPlugins,
        EngineConfig::new(48000, render::BLOCK),
    )
    .unwrap();
    let selection = render::Selection::new(&doc, &f.request().ticks, &[]).unwrap();
    let result = selection.pass(&Arc::new(plan), review::Tap::Master, 0, &mut || false);
    assert!(matches!(result, Err(Error("render_fault", _))));
}

#[test]
fn rejects_recipe_fallback_even_on_unselected_track_sharing_media() {
    let f = Fixture::new();
    for recipe in [json!({"version": 2, "instrument":"synth"}), json!(null)] {
        let mut tracks = f.doc.tracks().to_vec();
        let data = json!({"org.rizzdaw.pattern":recipe});
        let clip = (*tracks[0].clips()[0])
            .clone()
            .with_passthrough(Passthrough::from_json(data.to_string()));
        tracks[0] = Arc::new((*tracks[0]).clone().with_clips(vec![Arc::new(clip)]));
        let doc = f.doc.clone().with_tracks(tracks);
        fs::write(
            &f.project,
            encode_rizz(&doc, &Extensions::default(), &BuiltinParamCodec).unwrap(),
        )
        .unwrap();
        let mut req = f.request();
        req.tracks = vec![PULSE];
        assert!(matches!(
            req.execute(&mut || false),
            Err(Error("unsupported_pattern", _))
        ));
    }
}

#[test]
fn forged_wave_geometry_and_resample_expansion_fail_before_decode() {
    let f = Fixture::new();
    let path = f.dir.join("pulse.wav");
    let original = fs::read(&path).unwrap();
    let req = f.request();
    let attempt = |bytes: &[u8], frames, rate| {
        fs::write(&path, bytes).unwrap();
        let file = MediaRef::new(
            MediaId::from_u128(4),
            "pulse.wav",
            rizz_media::to_hex(&blake3::hash(bytes)),
            1,
            rate,
            frames,
        )
        .unwrap()
        .with_path_relative(Some("pulse.wav".into()));
        let doc = f
            .doc
            .clone()
            .with_sample_rate_hint(96000)
            .with_media(Arc::new(file));
        let selection = render::Selection::new(&doc, &req.ticks, &req.tracks).unwrap();
        media::Snapshot::capture(req.project, req.revision, &doc, &selection, &mut || false)
            .err()
            .unwrap()
            .0
    };
    assert_eq!(attempt(&original, 1, 48000), "unsupported_wav");
    let mut malformed = original.clone();
    malformed[32..34].fill(0);
    assert_eq!(attempt(&malformed, 96000, 48000), "unsupported_wav");
    let mut expanded = original;
    expanded.resize(44 + 3_000_000, 0);
    expanded[4..8].copy_from_slice(&3_000_036u32.to_le_bytes());
    expanded[24..28].copy_from_slice(&8000u32.to_le_bytes());
    expanded[28..32].copy_from_slice(&16000u32.to_le_bytes());
    expanded[40..44].copy_from_slice(&3_000_000u32.to_le_bytes());
    assert_eq!(attempt(&expanded, 1_500_000, 8000), "limit"); // 18M output frames
}

struct Fixture {
    dir: PathBuf,
    project: PathBuf,
    doc: Document,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("native-review-{}", ProjectId::new()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("pulse.wav");
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..96000 {
            writer
                .write_sample(if i == 24025 { 16384i16 } else { 0 })
                .unwrap();
        }
        writer.finalize().unwrap();
        let media = MediaId::from_u128(4);
        let file = MediaRef::new(
            media,
            "pulse.wav",
            rizz_media::to_hex(&rizz_media::hash_file(&path).unwrap()),
            1,
            48000,
            96000,
        )
        .unwrap()
        .with_path_relative(Some("pulse.wav".into()));
        let clip = |id| Clip::new(ClipId::from_u128(id), media, Ticks(0), Ticks(3840)).unwrap();
        let data = json!({"org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":{
            "version":1,"tone":"Silk","bars":1,"step":240,"root":0,"scale":"Chromatic","notes":[
                {"start":0,"duration":1700,"key":57,"velocity":90},
                {"start":961,"duration":310,"key":67,"velocity":100},
                {"start":1920,"duration":200,"key":69,"velocity":110}
            ]
        }}});
        let track = |id| Track::new(id, "track", Rgb::new(1, 2, 3));
        let source = track(SYNTH).with_clip(Arc::new(
            clip(5).with_passthrough(Passthrough::from_json(data.to_string())),
        ));
        let send = Patch {
            send: Some(RETURN),
            send_db: -3.,
            volume: vec![
                Point {
                    tick: 0,
                    value: -2.,
                },
                Point {
                    tick: 1536,
                    value: -18.,
                },
            ],
            ..Patch::default()
        };
        let echo = Patch {
            role: Role::Echo,
            ..Patch::default()
        }
        .apply(&track(RETURN))
        .unwrap();
        let limiter = DeviceSlot::new(
            DeviceId::from_u128(6),
            DeviceKind::Builtin(BuiltinKind::Limiter),
        );
        let doc = Document::new(ProjectMeta::new(
            ProjectId::from_u128(7),
            "test",
            "2026-01-01T00:00:00Z",
            "1",
        ))
        .with_sample_rate_hint(48000)
        .with_media(Arc::new(file))
        .with_track(Arc::new(send.apply(&source).unwrap()))
        .with_track(Arc::new(echo))
        .with_track(Arc::new(
            track(PULSE).with_mute(true).with_clip(Arc::new(clip(8))),
        ))
        .with_master(Arc::new(
            MasterBus::new().with_devices(vec![Arc::new(limiter)]),
        ));
        let project = dir.join("input.rizz");
        fs::write(
            &project,
            encode_rizz(&doc, &Extensions::default(), &BuiltinParamCodec).unwrap(),
        )
        .unwrap();
        Self { dir, project, doc }
    }

    fn request(&self) -> Request<'_> {
        Request {
            project: &self.project,
            revision: blake3::hash(&fs::read(&self.project).unwrap()),
            ticks: Ticks(961)..Ticks(1920),
            tracks: vec![SYNTH, PULSE],
            sentinel: None,
        }
    }
}

#[test]
fn full_float_export_matches_every_frame_with_echo_automation_sustain_and_latency() {
    let f = Fixture::new();
    let output = f.dir.join("reference.wav");
    let code = crate::project::render_command(&crate::args::RenderArgs {
        project: f.project.clone(),
        output: output.clone(),
        block: 512,
        rate: None,
        range_bars: None,
        pcm24: false,
        plugin_cache: None,
        trust_instruments: false,
    });
    assert_eq!(code, 0);
    let full: Vec<_> = hound::WavReader::open(output)
        .unwrap()
        .into_samples::<f32>()
        .map(|s| s.unwrap())
        .collect();
    assert_eq!(full.len(), 192000);
    let req = f.request();
    let selection = render::Selection::new(&f.doc, &req.ticks, &req.tracks).unwrap();
    let snapshot =
        media::Snapshot::capture(req.project, req.revision, &f.doc, &selection, &mut || false)
            .unwrap();
    let audio = selection
        .render(&f.doc, &snapshot.provider, &mut || false)
        .unwrap();
    assert_eq!(audio.latency, 128);
    let signals = audio.signals();
    assert!(signals[0].left.iter().any(|v| v.abs() > 0.001));
    let (reference, tail) = full[24025 * 2..48000 * 2].as_chunks::<2>();
    assert!(tail.is_empty());
    let audition = |cancel: &mut dyn FnMut() -> bool| {
        rizzdaw_cli::audition::render(&f.doc, &snapshot.provider, req.ticks.clone(), cancel)
    };
    assert_eq!(audition(&mut || true), Err("cancelled"));
    let preview = audition(&mut || false).unwrap();
    assert_eq!(preview.len(), 23975);
    assert!(
        preview
            .iter()
            .zip(reference)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
    );
    for (i, &frame) in reference.iter().enumerate() {
        assert_eq!(
            [signals[0].left[i], signals[0].right.unwrap()[i]],
            frame,
            "frame {i}"
        );
    }
    // Muted PCM pulse is still audible in the independent pass. Exactly 128
    // frames of master latency, no displacement from echo or block rounding.
    assert_eq!(signals[2].left.iter().position(|v| *v > 0.1), Some(128));
    let result = req.execute(&mut || false).unwrap();
    assert_eq!(result["report"]["symbolic"]["tracks"][0]["onsets"], 1);
    assert_eq!(
        result["report"]["symbolic"]["tracks"][0]["velocity_min"],
        100
    );
}

#[test]
fn cancellation_in_preroll_and_late_replacements_publish_nothing() {
    let f = Fixture::new();
    let mut req = f.request();
    req.tracks.clear();
    let selection = render::Selection::new(&f.doc, &req.ticks, &req.tracks).unwrap();
    let snapshot =
        media::Snapshot::capture(req.project, req.revision, &f.doc, &selection, &mut || false)
            .unwrap();
    let mut checks = 0;
    let interrupted = selection.render(&f.doc, &snapshot.provider, &mut || {
        checks += 1;
        checks == 10 // well before the 47th block containing frame 24025
    });
    assert!(matches!(interrupted, Err(Error("cancelled", _))));

    // Count checkpoints in a clean run, then replace bytes late during the
    // same deterministic computation. No timing assumptions or sleeps.
    let mut total = 0;
    let baseline = req
        .execute(&mut || {
            total += 1;
            false
        })
        .unwrap();
    for (path, code) in [
        (f.dir.join("pulse.wav"), "media_changed"),
        (f.project.clone(), "stale_revision"),
    ] {
        let original = fs::read(&path).unwrap();
        let mut changed = original.clone();
        *changed.last_mut().unwrap() ^= 1;
        let mut count = 0;
        let error = req
            .execute(&mut || {
                count += 1;
                if count == total - 10 {
                    fs::write(&path, &changed).unwrap();
                }
                false
            })
            .unwrap_err();
        assert_eq!(error.0, code);
        fs::write(&path, original).unwrap();
    }
    assert_eq!(req.execute(&mut || false).unwrap(), baseline);
}

#[test]
fn preflight_rejects_duration_pass_memory_and_header_overruns() {
    let f = Fixture::new();
    let req = f.request();
    let choose =
        |start, end| render::Selection::new(&f.doc, &(Ticks(start)..Ticks(end)), &req.tracks);
    assert!(choose(0, 192000).is_ok()); // 4.8M frames per signal
    assert!(choose(0, 192001).is_err());
    assert!(choose(575999, 576001).is_err()); // >300s from origin
    assert!(choose(430000, 430001).is_err()); // >32M frames across three passes
    assert!(choose(0, i64::MAX).is_err());
    let mut selection = choose(0, 1).unwrap();
    selection.reserved_bytes = 256 << 20;
    let capture =
        || media::Snapshot::capture(req.project, req.revision, &f.doc, &selection, &mut || false);
    assert!(matches!(capture(), Err(Error("limit", _))));
    let path = f.dir.join("pulse.wav");
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len((96 << 20) + 1)
        .unwrap();
    assert!(matches!(req.execute(&mut || false), Err(Error("limit", _))));
    let mut bytes = fs::read(&f.project).unwrap();
    bytes[48..56].copy_from_slice(&((2u64 << 20) + 1).to_le_bytes());
    fs::write(&f.project, &bytes).unwrap();
    assert!(matches!(
        f.request().execute(&mut || false),
        Err(Error("limit", _))
    ));
}

#[test]
fn newer_schema_is_refused_read_only_before_selection_or_media() {
    let f = Fixture::new();
    let mut data =
        rizz_persist::project::to_json_value(&f.doc, &Extensions::default(), &BuiltinParamCodec)
            .unwrap();
    data["schema_version"] = json!(999);
    let bytes = serde_json::to_vec(&data).unwrap();
    let path = f.dir.join("newer.rizz.json");
    fs::write(&path, &bytes).unwrap();
    let entries = fs::read_dir(&f.dir).unwrap().count();
    let request = Request {
        project: &path,
        revision: blake3::hash(&bytes),
        ticks: Ticks(961)..Ticks(1920),
        tracks: vec![SYNTH],
        sentinel: None,
    };
    let error = request.execute(&mut || false).unwrap_err();
    assert_eq!(error.0, "unsupported_project");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(&f.dir).unwrap().count(), entries);
}
