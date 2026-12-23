//! Black-box tests: use the same machine-readable interface a caller sees.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use rizz_core::document::{Blake3Hex, Blob};
use rizz_core::{
    Clip, ClipId, DeviceId, DeviceKind, DeviceSlot, Document, MediaId, MediaRef, PluginInstanceId,
    ProjectId, ProjectMeta, Rgb, Ticks, Track, TrackId,
};
use rizz_persist::{Extensions, NoCodec};
use serde_json::{Value, json};

#[path = "agent/sound_design.rs"]
mod sound_design;

struct Session(PathBuf);

impl Drop for Session {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Session {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("rizz-recipe-test-{}", ProjectId::new()));
        fs::create_dir(&dir).unwrap();
        let id = MediaId::new();
        let media = MediaRef::new(
            id,
            "not-loaded.wav",
            Blake3Hex::new("00".repeat(32)).unwrap(),
            2,
            48000,
            192000,
        )
        .unwrap()
        .with_path_relative(Some("samples/lead.wav".into()));
        let clip = Clip::new(ClipId::new(), id, Ticks(0), Ticks(3840))
            .unwrap()
            .with_name("Hook");
        let plugin = DeviceSlot::new(
            DeviceId::new(),
            DeviceKind::Clap {
                plugin_id: "org.rizzdaw.unavailable".into(),
                plugin_name: "Unavailable".into(),
                instance: PluginInstanceId::new(),
                state: Some(Blob::new(vec![1, 2, 3])),
            },
        );
        let mut doc = Document::new(ProjectMeta::new(
            ProjectId::new(),
            "Exercise",
            "2026-12-12T00:00:00Z",
            "0.1.0",
        ))
        .with_media(media.into())
        .with_track(
            Track::new(TrackId::new(), "Lead", Rgb::new(10, 20, 30))
                .with_clip(clip.into())
                .with_devices(vec![plugin.into()])
                .into(),
        );
        for track in ["Kit", "Kit"] {
            doc = doc.with_track(Track::new(TrackId::new(), track, Rgb::new(12, 13, 14)).into());
        }
        let mut data =
            rizz_persist::project::to_json_value(&doc, &Extensions::default(), &NoCodec).unwrap();
        data["future"] = json!({"root":42});
        data["project"]["extensions"]["future"] = json!([1, 2, 3]);
        let lead = &mut data["project"]["tracks"][0];
        lead["future"] = json!({"key":55});
        lead["devices"][0]["future"] = json!(false);
        lead["clips"][0]["future"] = json!("retained");
        lead["clips"][0]["org.rizzdaw.pattern"] = json!({"version":1,"instrument":"synth","midi":{
            "version":1,"bars":1,"step":240,"root":0,"scale":"Major","tone":"Silk",
            "notes":[{"key":60,"start":0,"duration":240,"velocity":90}]}});
        fs::write(dir.join("in.rizz.json"), data.to_string()).unwrap();
        Self(dir)
    }

    fn call(&self, args: &[&str], stdin: &str, ok: bool) -> Value {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rizzdaw-cli"))
            .args(args)
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert_eq!(result.status.success(), ok, "{args:?}: {result:?}");
        let (content, other) = if ok {
            (result.stdout, result.stderr)
        } else {
            (result.stderr, result.stdout)
        };
        assert!(other.is_empty());
        let value: Value = serde_json::from_slice(&content).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["ok"], ok);
        value
    }

    fn apply(&self, actions: Value, ok: bool) -> Value {
        self.call(
            &["apply", "in.rizz.json", "-", "out.rizz"],
            &json!({"version":1,"actions":actions}).to_string(),
            ok,
        )
    }

    fn data(&self, file: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(file)).unwrap()).unwrap()
    }
}

#[test]
fn forge_preset_discovery_expands_all_banks_and_reopens_a_macro_edit() {
    let s = Session::new();
    let mut source = s.data("in.rizz.json");
    source["project"]["tracks"][0]["devices"] = json!([]);
    fs::write(s.0.join("in.rizz.json"), source.to_string()).unwrap();
    let catalog = s.call(&["actions"], "", true);
    let presets = catalog["forge_presets"].as_array().unwrap();
    assert_eq!(presets.len(), 128);
    assert_eq!(presets.iter().filter(|p| p["macros"] == true).count(), 48);
    assert_eq!(
        catalog["forge_macros"]["M1"]["divisions"],
        json!(["1/4", "1/8", "1/8T", "1/16"])
    );
    let mut banks = std::collections::BTreeSet::new();
    let mut names = std::collections::BTreeSet::new();
    for p in presets {
        assert!(names.insert(p["name"].as_str().unwrap()));
        assert!(p["key_range"][0].as_u64().unwrap() < p["key_range"][1].as_u64().unwrap());
        assert!(p["tags"].as_array().unwrap().contains(&p["genre"]));
        let bank = p["bank"].as_str().unwrap();
        if banks.insert(bank) {
            let recipe =
                json!({"version":1,"actions":[{"op":"forge","track":"Lead","preset":p["name"]}]});
            let plan = s.call(&["plan", "in.rizz.json", "-"], &recipe.to_string(), true);
            let patch = &plan["state"]["tracks"][0]["forge"]["patch"];
            assert_eq!(patch["preset"], p["name"]);
            assert!(patch["set"]["osc1.table"].is_string());
        }
    }
    assert_eq!(banks.len(), 8);
    let insert = json!({"op":"insert","track":"Lead","type":"builtin.shaper","params":{"drive_db":6,"bias":0.125}});
    let choose = json!({"op":"forge","track":"Lead","preset":"Crosswalk",
        "macros":{"M1":0.75,"M2":0.5,"M3":0.25,"M4":0.125}});
    s.apply(json!([insert, insert, choose]), false);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    let applied = s.apply(json!([insert, choose]), true);
    let reopened = s.call(&["inspect", "out.rizz"], "", true);
    let track = &reopened["tracks"][0];
    assert_eq!(track["forge"], applied["state"]["tracks"][0]["forge"]);
    let patch = &track["forge"]["patch"];
    assert_eq!(patch["preset"], "Crosswalk");
    assert!(patch.get("macros").is_none());
    assert_eq!(patch["set"]["lfo1.sync"], "1/16");
    assert!(patch["set"].get("lfo1.pattern").is_none());
    assert_eq!(patch["route"][0]["depth"], 0.25);
    assert_eq!(patch["set"]["filter1.drive"], 0.125);
    assert_eq!(patch["set"]["osc1.pos"], 0.125);
    assert_eq!(track["devices"][0]["params"]["drive_db"], 9.);
    assert_eq!(track["devices"][0]["params"]["bias"], 0.125);
    let edit =
        json!({"version":1,"actions":[{"op":"forge","track":"Lead","set":{"osc1.level":0.2}}]});
    let next = s.call(&["plan", "out.rizz", "-"], &edit.to_string(), true);
    let mut expected = patch.clone();
    expected["set"]["osc1.level"] = json!(0.2);
    assert_eq!(next["state"]["tracks"][0]["forge"]["patch"], expected);
}

#[test]
fn forge_plan_is_read_only_and_apply_publishes_one_relocatable_print() {
    let s = Session::new();
    let mut source = s.data("in.rizz.json");
    source["project"]["tracks"][0]["devices"] = json!([]);
    let input = s.0.join("in.rizz.json");
    fs::write(&input, source.to_string()).unwrap();
    let original = fs::read(&input).unwrap();
    let actions = s.call(&["actions"], "", true);
    let parameters = actions["forge"].as_object().unwrap();
    assert_eq!(parameters.len(), 398);
    assert_eq!(
        parameters
            .values()
            .filter(|p| p.get("depth_target").is_some())
            .count(),
        16
    );
    for slot in 1..=16 {
        let key = format!("matrix.{slot}.depth");
        let p = &parameters[&key];
        assert_eq!(p["depth_target"], format!("forge:{key}"));
        assert_eq!(p["requires_route"], slot);
        assert_eq!(p["plain"], json!([-1.0, 1.0]));
        assert!(p.get("target").is_none());
    }
    assert_eq!(
        parameters
            .values()
            .filter(|p| p.get("target").is_some())
            .count(),
        7
    );
    assert_eq!(
        parameters["filter1.cutoff"]["plain"],
        json!([20.0, 20000.0])
    );
    assert_eq!(
        parameters["filter1.cutoff"]["target"],
        "forge:filter1.cutoff"
    );
    assert_eq!(parameters["lfo1.bipolar"]["type"], "boolean");
    assert_eq!(
        parameters["lfo1.pattern"]["type"],
        json!(["object", "null"])
    );
    let spec = actions["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["op"] == "forge")
        .unwrap();
    let mut example = spec["example"].clone();
    example["track"] = json!("Lead");
    let recipe = json!({"version":1,"actions":[
        example,
        {"op":"mix","track":"Lead","name":"Low"},
        {"op":"forge","track":"Low","set":{"filter1.cutoff":0.375}},
        {"op":"modulate","track":"Low","source":{"type":"lfo","sync":"1/8T"},
         "targets":[{"param":"forge:osc1.pos","depth":0.15}]},
        {"op":"automate","track":"Low","target":"forge:filter1.cutoff","points":[{"tick":0,"value":400},{"tick":480,"value":1600}]}
    ]})
    .to_string();
    let plan = s.call(&["plan", "in.rizz.json", "-"], &recipe, true);
    assert_eq!(plan["changed"], true);
    let planned = &plan["state"]["tracks"][0]["forge"]["patch"];
    assert_eq!(planned["set"]["filter1.cutoff"], 0.375);
    let curves = &plan["state"]["tracks"][0]["forge_lanes"];
    assert_eq!(curves["lanes"][0]["points"][1]["value"], 1600.0);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);

    let result = s.call(&["apply", "in.rizz.json", "-", "out.rizz"], &recipe, true);
    let track = &result["state"]["tracks"][0];
    assert_eq!(&track["forge"]["patch"], planned);
    assert_eq!(&track["forge_lanes"], curves);
    assert_eq!(track["clips"].as_array().unwrap().len(), 1);
    let inspected = s.call(&["inspect", "out.rizz"], "", true);
    assert_eq!(inspected["tracks"][0]["forge"], track["forge"]);
    assert_eq!(fs::read(&input).unwrap(), original);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 3);

    // Move the project and all generated files, invalidating the absolute
    // path. The missing original synth WAV must never be read by the recipe.
    let moved = s.0.join("Moved");
    fs::create_dir(&moved).unwrap();
    for entry in fs::read_dir(&s.0).unwrap() {
        let entry = entry.unwrap();
        if entry.path() != input && entry.path() != moved {
            fs::rename(entry.path(), moved.join(entry.file_name())).unwrap();
        }
    }
    let output = moved.join("out.rizz");
    let factory = rizz_engine::DspProcessorFactory::new();
    let host = rizzdaw_cli::forge::ProjectForge::new(&output, &NoCodec, &factory);
    let loaded = rizz_persist::open_project(&output, &host).unwrap();
    let low = &loaded.document.tracks()[0];
    let slot = low.native_instrument().unwrap();
    let fields: Value = serde_json::from_str(low.passthrough().as_json().unwrap()).unwrap();
    let motion = &fields[rizz_engine::modulators::KEY]["modulators"][0]["targets"][0];
    assert_eq!(motion["param"], "forge.osc1.pos");
    assert!(motion.get("device").is_none());
    let mut bank = rizz_engine::forge_node::lanes::Lanes::read(low).unwrap();
    assert_eq!(bank.lanes[0].target, "forge.filter1.cutoff");
    assert_eq!(bank.lanes[0].points[1].value, 1600.);
    bank.lanes[0].points[1].value = 900.;
    let edited = (**low).clone().with_passthrough(bank.apply(low).unwrap());
    let mut tracks = loaded.document.tracks().to_vec();
    tracks[0] = edited.clone().into();
    let stale = (*loaded.document).clone().with_tracks(tracks);
    assert!(host.verify(&stale, &edited, slot).is_err());
    assert_eq!(slot.id.to_string(), track["forge"]["id"].as_str().unwrap());
    let media = &loaded.document.media()[&low.clips()[0].media()];
    let path = moved.join(media.path_relative().unwrap());
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    let mut wave = hound::WavReader::open(path).unwrap();
    assert_eq!(wave.spec().channels, 2);
    assert!(
        wave.samples::<f32>()
            .take(48_000)
            .any(|s| s.unwrap().abs() > 0.001)
    );
}

#[test]
fn saved_forge_rejects_insert_motion_even_without_a_patch_edit() {
    const SLOT: &str = "org.rizzdaw.forge";
    let s = Session::new();
    let mut source = s.data("in.rizz.json");
    source["project"]["tracks"][0]["devices"] = json!([]);
    fs::write(s.0.join("in.rizz.json"), source.to_string()).unwrap();
    let insert =
        json!({"op":"insert","track":"Lead","type":"builtin.filter","params":{"freq_hz":400}});
    let convert = json!({"op":"forge","track":"Lead","preset":"Wobble 1/8T"});
    let motion = json!({"op":"modulate","track":"Lead","source":{"type":"lfo"},
        "targets":[{"device":"Filter","param":"freq_hz","depth":0.25}]});
    let recipe = |actions: Value| json!({"version":1,"actions":actions}).to_string();
    // Confirm that the same insert and source are valid on an ordinary track.
    s.call(
        &["plan", "in.rizz.json", "-"],
        &recipe(json!([insert, motion])),
        true,
    );
    let draft = s.apply(json!([insert, convert, motion]), false);
    assert_eq!(draft["error"]["index"], 2);
    // The inverse order is ordinary insert motion until conversion binds
    // the entire graph. Reject that last step before publishing a print.
    let reverse = s.apply(json!([insert, motion, convert]), false);
    assert_eq!(reverse["error"]["index"], 2);
    assert!(
        reverse["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Forge targets only")
    );
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    s.call(
        &["apply", "in.rizz.json", "-", "saved.rizz.json"],
        &recipe(json!([insert, convert])),
        true,
    );
    let saved = s.data("saved.rizz.json");
    let tempo = json!({"op":"tempo","bpm":157});
    let mut renamed = motion.clone();
    renamed["track"] = json!("Bass");
    for (index, actions) in [
        (0, json!([motion])),
        (0, json!([motion, tempo])),
        (1, json!([tempo, motion])),
        (
            1,
            json!([{"op":"mix","track":"Lead","name":"Bass"},renamed]),
        ),
        (1, json!([convert, motion])),
    ] {
        let edits = recipe(actions);
        let plan = s.call(&["plan", "saved.rizz.json", "-"], &edits, false);
        let apply = s.call(
            &["apply", "saved.rizz.json", "-", "bad.rizz"],
            &edits,
            false,
        );
        assert_eq!(plan["error"], apply["error"]);
        assert_eq!(plan["error"]["index"], index);
        assert!(
            plan["error"]["message"]
                .as_str()
                .unwrap()
                .contains("targets[0].param")
        );
    }
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 3);
    // Disabled and future slots still own their compatibility clips.
    for (key, value) in [("enabled", json!(false)), ("version", json!(2))] {
        let mut opaque = saved.clone();
        let track = &mut opaque["project"]["tracks"][0];
        track[SLOT][key] = value;
        let trim = json!({"op":"trim","track":"Lead","clip":track["clips"][0]["id"],"edge":"start","delta_ticks":10});
        fs::write(s.0.join("opaque.rizz.json"), opaque.to_string()).unwrap();
        for (edit, field) in [(&trim, "backing"), (&motion, "targets[0].param")] {
            let error = s.call(
                &["apply", "opaque.rizz.json", "-", "bad.rizz"],
                &recipe(json!([edit])),
                false,
            );
            assert!(error["error"]["message"].as_str().unwrap().contains(field));
        }
    }
    assert!(!s.0.join("bad.rizz").exists());
    // A device lane is post-instrument and can safely reuse the saved print.
    let edit = json!({"op":"automate","track":"Lead","target":"device:Filter/freq_hz",
        "points":[{"tick":0,"value":200},{"tick":960,"value":800}]});
    s.call(
        &["apply", "saved.rizz.json", "-", "curve.rizz.json"],
        &recipe(json!([edit])),
        true,
    );
    let updated = s.data("curve.rizz.json");
    assert_eq!(
        updated["project"]["tracks"][0]["clips"],
        saved["project"]["tracks"][0]["clips"]
    );
    let path = s.0.join("curve.rizz.json");
    let factory = rizz_engine::DspProcessorFactory::new();
    let host = rizzdaw_cli::forge::ProjectForge::new(&path, &NoCodec, &factory);
    let verified = rizz_persist::open_project(&path, &host).unwrap();
    assert!(verified.document.tracks()[0].native_instrument().is_some());
    assert_eq!(s.data("saved.rizz.json"), saved);
}

#[test]
fn saved_forge_lane_reprint_preserves_overlapping_sources_and_rejects_stale_wrappers() {
    use rizz_engine::forge_score::KEY;
    const SLOT: &str = "org.rizzdaw.forge";
    let s = Session::new();
    let mut source = s.data("in.rizz.json");
    let lead = &mut source["project"]["tracks"][0];
    lead["devices"] = json!([]);
    let first = &mut lead["clips"][0];
    first["source_offset_frames"] = json!(100);
    first["length_ticks"] = json!(1920);
    let mut second = first.clone();
    second["id"] = json!(ClipId::new());
    second["start_ticks"] = json!(60);
    second["source_offset_frames"] = json!(200);
    lead["clips"].as_array_mut().unwrap().push(second);
    fs::write(s.0.join("in.rizz.json"), source.to_string()).unwrap();
    let convert =
        json!({"version":1,"actions":[{"op":"forge","track":"Lead","set":{"filter1.cutoff":0.4}}]});
    s.call(
        &["apply", "in.rizz.json", "-", "one.rizz.json"],
        &convert.to_string(),
        true,
    );
    let one = s.data("one.rizz.json");
    let before = &one["project"]["tracks"][0];
    let clips = &before["clips"][0][KEY]["clips"];
    assert_eq!(clips.as_array().unwrap().len(), 2);
    assert_eq!(clips[0]["sourceOffset"], 100);
    assert_eq!(clips[1]["sourceOffset"], 200);
    let lane = json!({"version":1,"actions":[{"op":"automate","track":"Lead","target":"forge:filter1.cutoff",
        "points":[{"tick":0,"value":12000},{"tick":240,"value":9000}]}]}).to_string();
    let plan = s.call(&["plan", "one.rizz.json", "-"], &lane, true);
    assert_eq!(plan["state"]["tracks"][0]["forge"], before[SLOT]);
    s.call(
        &["apply", "one.rizz.json", "-", "two.rizz.json"],
        &lane,
        true,
    );
    let two = s.data("two.rizz.json");
    let after = &two["project"]["tracks"][0];
    assert_eq!(after[SLOT], before[SLOT]);
    assert_eq!(after["clips"][0]["id"], before["clips"][0]["id"]);
    assert_eq!(&after["clips"][0][KEY]["clips"], clips);
    assert_ne!(
        after["clips"][0][KEY]["renderKey"],
        before["clips"][0][KEY]["renderKey"]
    );
    let backing = |name: &str| {
        let path = s.0.join(name);
        let old = rizz_persist::open_project(&path, &NoCodec).unwrap();
        let track = &old.document.tracks()[0];
        assert!(track.native_instrument().is_none());
        assert_eq!(track.clips().len(), 1);
        let media = &old.document.media()[&track.clips()[0].media()];
        let path = s.0.join(media.path_relative().unwrap());
        let mut wav = hound::WavReader::open(path).unwrap();
        wav.samples::<f32>()
            .take(48_000)
            .map(|x| x.unwrap())
            .collect::<Vec<_>>()
    };
    let new_pcm = backing("two.rizz.json");
    assert!(backing("one.rizz.json") != new_pcm);
    let copy = json!({"version":1,"actions":[{"op":"mix","track":"Lead","pan":0.25}]}).to_string();
    s.call(&["apply", "two.rizz.json", "-", "legacy.rizz"], &copy, true);
    assert!(backing("legacy.rizz") == new_pcm);
    let path = s.0.join("legacy.rizz");
    let factory = rizz_engine::DspProcessorFactory::new();
    let host = rizzdaw_cli::forge::ProjectForge::new(&path, &NoCodec, &factory);
    let live = rizz_persist::open_project(&path, &host).unwrap();
    let track = &live.document.tracks()[0];
    assert!(track.native_instrument().is_some());
    let bank = rizz_engine::forge_node::lanes::Lanes::read(track).unwrap();
    assert_eq!(bank.lanes[0].points[0].value, 12000.);
    let tweak =
        json!({"version":1,"actions":[{"op":"forge","track":"Lead","set":{"osc1.pos":0.25}}]})
            .to_string();
    let edited = s.call(&["plan", "legacy.rizz", "-"], &tweak, true);
    let settings = &edited["state"]["tracks"][0]["forge"];
    assert_eq!(settings["id"], before[SLOT]["id"]);
    assert_eq!(settings["patch"]["set"]["filter1.cutoff"], 0.4);
    assert_eq!(settings["patch"]["set"]["osc1.pos"], 0.25);
    let wrapper = &after["clips"][0];
    let damaged=json!({"version":1,"actions":[{"op":"clip","track":"Lead","clip":wrapper["id"],"gain_db":-6}]}).to_string();
    let error = s.call(
        &["apply", "legacy.rizz", "-", "damage.rizz"],
        &damaged,
        false,
    );
    assert_eq!(error["error"]["index"], 0);
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("backing")
    );
    assert!(!s.0.join("damage.rizz").exists());
    let tempo = json!({"version":1,"actions":[{"op":"tempo","bpm":157}]}).to_string();
    s.call(
        &["apply", "legacy.rizz", "-", "faster.rizz.json"],
        &tempo,
        true,
    );
    let faster = s.data("faster.rizz.json");
    let reprinted = &faster["project"]["tracks"][0]["clips"][0];
    assert_eq!(reprinted["id"], wrapper["id"]);
    assert_eq!(reprinted[KEY]["clips"], wrapper[KEY]["clips"]);
    assert_ne!(reprinted[KEY]["renderKey"], wrapper[KEY]["renderKey"]);
    let path = s.0.join("faster.rizz.json");
    let host = rizzdaw_cli::forge::ProjectForge::new(&path, &NoCodec, &factory);
    let verified = rizz_persist::open_project(&path, &host).unwrap();
    assert_eq!(verified.document.tempo().get(), 157.);
    assert_eq!(
        verified.document.tracks()[0].native_instrument(),
        track.native_instrument()
    );
    for field in ["version", "moved", "stale", "disabled"] {
        let mut bad = two.clone();
        let track = &mut bad["project"]["tracks"][0];
        match field {
            "version" => track[SLOT]["version"] = json!(2),
            "moved" => track["clips"][0]["start_ticks"] = json!(10),
            "stale" => track[SLOT]["patch"]["set"]["filter1.cutoff"] = json!(0.9),
            _ => track[SLOT]["enabled"] = json!(false),
        }
        fs::write(s.0.join("bad.rizz.json"), bad.to_string()).unwrap();
        let result = s.call(
            &["apply", "bad.rizz.json", "-", "bad-out.rizz"],
            &tweak,
            false,
        );
        assert_eq!(result["error"]["index"], 0, "{field}: {result}");
        assert!(!s.0.join("bad-out.rizz").exists());
    }
    assert_eq!(s.data("one.rizz.json"), one);
    assert_eq!(s.data("two.rizz.json"), two);
}

#[test]
fn forge_plan_shares_the_last_bytes_of_the_recipe_budget_with_attached_wavs() {
    let s = Session::new();
    let mut source = s.data("in.rizz.json");
    source["project"]["tempo_bpm"] = json!(120);
    source["project"]["sample_rate_hint"] = json!(192000);
    let lead = &mut source["project"]["tracks"][0];
    lead["devices"] = json!([]);
    // At 120 BPM the final note ends at tick 26,160, or 13.625 s.
    // 43.625 s with tail at stereo 192 kHz float32 = 67,008,000 bytes.
    // With a 4 KiB reservation this leaves exactly 96,768 bytes of 64 MiB.
    lead["clips"][0]["start_ticks"] = json!(25920);
    fs::write(s.0.join("in.rizz.json"), source.to_string()).unwrap();
    for (name, count) in [("fits.wav", 48362), ("over.wav", 48363)] {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(s.0.join(name), spec).unwrap();
        for _ in 0..count {
            wav.write_sample(0_i16).unwrap();
        }
        wav.finalize().unwrap();
    }
    assert_eq!(fs::metadata(s.0.join("fits.wav")).unwrap().len(), 96768);
    let synth = json!({"op":"forge","track":"Lead","preset":"Wobble 1/8T"});
    let audio = |name: &str| json!({"op":"audio","name":"New audio","file":name});
    let fits = json!({"version":1,"actions":[synth,audio("fits.wav")]}).to_string();
    s.call(&["plan", "in.rizz.json", "-"], &fits, true);
    for (index, actions) in [
        (0, json!([synth, audio("over.wav")])),
        (1, json!([audio("over.wav"), synth])),
    ] {
        let recipe = json!({"version":1,"actions":actions}).to_string();
        let err = s.call(&["plan", "in.rizz.json", "-"], &recipe, false);
        assert_eq!(err["error"]["index"], index);
        assert!(err["error"]["message"].as_str().unwrap().contains("64 MiB"));
    }
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 3);
}

#[test]
fn opaque_forge_rack_is_inert_and_round_trips_through_unrelated_edits() {
    const RACK: &str = rizz_engine::forge_node::lanes::RACK_KEY;
    for opaque in [
        json!([]),
        json!(false),
        json!("later"),
        json!(42),
        json!({"version":2,"mappings":[]}),
    ] {
        let s = Session::new();
        let mut original = s.data("in.rizz.json");
        original["project"]["tracks"][0][RACK] = opaque.clone();
        fs::write(s.0.join("in.rizz.json"), original.to_string()).unwrap();
        let view = s.call(&["inspect", "in.rizz.json"], "", true);
        assert!(view["tracks"][0].get("forge_rack").is_none());
        let unrelated =
            json!({"version":1,"actions":[{"op":"mix","track":"Lead","pan":0.5}]}).to_string();
        s.call(
            &["apply", "in.rizz.json", "-", "out.rizz.json"],
            &unrelated,
            true,
        );
        let roundtrip = s.data("out.rizz.json");
        assert_eq!(roundtrip["project"]["tracks"][0][RACK], opaque);
    }
}

#[test]
fn forge_rack_macro_uses_log_range_before_motion_and_reprints_saved_automation() {
    use rizz_core::{ConstantTempoMap, TimeMap};
    use rizz_dsp::forge::matrix::TrackInput;
    use rizz_engine::{
        forge_node::{CONTROLS, ForgeNode, Hooks},
        forge_score,
    };
    struct CheckBases(i64);
    impl Hooks for CheckBases {
        fn controls(&mut self, inputs: &mut [TrackInput; CONTROLS]) {
            // Endpoints are physical Hz. Halfway down two decades = 1 kHz.
            let at = inputs[0].sample;
            if at == 0 {
                assert_eq!(inputs[0].base_plain, 10_000.);
            }
            if at == self.0 / 2 {
                assert!((inputs[0].base_plain - 1000.).abs() < 0.01);
            }
            if at >= self.0 {
                assert_eq!(inputs[0].base_plain, 100.);
            }
            assert_eq!(inputs[4].base_plain, 0.75);
        }
    }
    let s = Session::new();
    let mut input = s.data("in.rizz.json");
    input["project"]["tracks"][0]["devices"] = json!([]);
    fs::write(s.0.join("in.rizz.json"), input.to_string()).unwrap();
    let forge = json!({"op":"forge","track":"Lead","set":{"filter1.cutoff":0.4}});
    let map = json!({"op":"forge_rack","track":"Lead","values":[0,0,0,0,0,0,0,0.75],
        "mappings":[{"macro":1,"target":"forge.filter1.cutoff","start":10000,"end":100},
                    {"macro":8,"target":"forge.osc1.level","start":0,"end":1}]});
    for bad in [
        json!([1, "forge.osc1.pos", 0, 1]),
        json!({"macro":9,"target":"forge.osc1.pos","start":0,"end":1}),
        json!({"macro":1,"target":"forge.filter1.cutoff","start":20,"end":20001}),
        json!({"macro":1,"target":"forge.osc1.unison","start":1,"end":4}),
        map["mappings"][0].clone(),
    ] {
        let mut edit = map.clone();
        edit["mappings"].as_array_mut().unwrap().push(bad);
        let denied = s.apply(json!([forge, edit]), false);
        assert_eq!(denied["error"]["index"], 1);
    }
    let lane = json!({"op":"automate","track":"Lead","target":"rack:macro.1","points":[{"tick":0,"value":0},{"tick":96,"value":1}]});
    let recipe = json!({"version":1,"actions":[forge,map,lane]}).to_string();
    let plan = s.call(&["plan", "in.rizz.json", "-"], &recipe, true);
    assert_eq!(plan["state"]["tracks"][0]["forge_rack"]["bypass"], false);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    let action = s.call(
        &["apply", "in.rizz.json", "-", "mapped.rizz.json"],
        &recipe,
        true,
    );
    assert_eq!(
        action["state"]["tracks"][0]["forge_rack"],
        plan["state"]["tracks"][0]["forge_rack"]
    );
    let path = s.0.join("mapped.rizz.json");
    let factory = rizz_engine::DspProcessorFactory::new();
    let worker = rizzdaw_cli::forge::ProjectForge::new(&path, &NoCodec, &factory);
    let live = rizz_persist::open_project(&path, &worker).unwrap();
    let doc = &live.document;
    let track = &doc.tracks()[0];
    let slot = track.native_instrument().unwrap();
    let patch = worker.verify(doc, track, slot).unwrap().unwrap();
    let media = &doc.media()[&track.clips()[0].media()];
    let clock = ConstantTempoMap::new(doc.tempo(), media.native_rate()).unwrap();
    let score = forge_score::read(doc, track, slot.id, &clock, &mut Default::default()).unwrap();
    let mut node = ForgeNode::prepare(clock, patch, &score.notes).unwrap();
    let end = clock.ticks_to_samples(Ticks(96)).get();
    let positions: Vec<i64> = (0..end + 128).collect();
    let mut l = vec![0.; positions.len()];
    let mut r = l.clone();
    node.render_with(&positions, &mut l, &mut r, &mut CheckBases(end));
    let mut wav = hound::WavReader::open(s.0.join(media.path_relative().unwrap())).unwrap();
    let mut pcm = wav.samples::<f32>();
    assert!(l.iter().any(|s| s.abs() > 0.001));
    for x in l.into_iter().zip(r).flat_map(|(a, b)| [a, b]) {
        assert_eq!(x.to_bits(), pcm.next().unwrap().unwrap().to_bits());
    }
    let clear=json!({"version":1,"actions":[{"op":"automate","track":"Lead","target":"rack:macro.1","points":[]}]}).to_string();
    s.call(
        &["apply", "mapped.rizz.json", "-", "cleared.rizz.json"],
        &clear,
        true,
    );
    let before = s.data("mapped.rizz.json");
    let after = s.data("cleared.rizz.json");
    let key =
        |v: &Value| v["project"]["tracks"][0]["clips"][0][forge_score::KEY]["renderKey"].clone();
    assert_ne!(key(&before), key(&after));
    assert_eq!(
        after["project"]["tracks"][0]["org.rizzdaw.music-rack"]["macros"][7],
        0.75
    );
}

#[test]
fn forge_errors_do_not_publish_partial_projects_or_media() {
    let s = Session::new();
    let draft = json!({"op":"forge","track":"Lead","set":{"filter1.cutoff":0.3}});
    let rejected = s.apply(json!([draft]), false);
    assert_eq!(rejected["error"]["index"], 0); // unresolved plugin
    let mut source = s.data("in.rizz.json");
    source["project"]["tracks"][0]["devices"] = json!([]);
    fs::write(s.0.join("in.rizz.json"), source.to_string()).unwrap();
    for (key, value) in [
        ("filter1.mode", 1.),
        ("filter1.cutoff", 19.),
        ("osc1.pos", 1.01),
    ] {
        let rejected = s.apply(json!([draft,{"op":"automate","track":"Lead","target":format!("forge:{key}"),"points":[{"tick":0,"value":value}]}]), false);
        assert_eq!(rejected["error"]["index"], 1);
    }
    let rejected = s.apply(
        json!([draft,{"op":"forge","track":"Lead","set":{"unknown":1}}]),
        false,
    );
    assert_eq!(rejected["error"]["index"], 1);
    let duplicate = r#"{"version":1,"actions":[{"op":"forge","track":"Lead","set":{"osc1.pos":0,"osc1.\u0070os":1}}]}"#;
    let rejected = s.call(
        &["apply", "in.rizz.json", "-", "out.rizz"],
        duplicate,
        false,
    );
    assert_eq!(rejected["error"]["index"], 0);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    fs::write(s.0.join("out.rizz"), b"preserve").unwrap();
    let rejected = s.apply(json!([draft]), false);
    assert_eq!(rejected["error"]["code"], "output_exists");
    assert_eq!(fs::read(s.0.join("out.rizz")).unwrap(), b"preserve");
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 2);
    #[cfg(unix)]
    {
        // A dangling link gets past the existence hint but cannot be
        // replaced by the final hard link. Roll back the already made WAV.
        let link = s.0.join("late.rizz");
        std::os::unix::fs::symlink("absent", &link).unwrap();
        let recipe = json!({"version":1,"actions":[draft]}).to_string();
        let rejected = s.call(&["apply", "in.rizz.json", "-", "late.rizz"], &recipe, false);
        assert_eq!(rejected["error"]["code"], "output_exists");
        assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("absent"));
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 3);
    }
}

#[test]
fn discovery_and_examples_form_a_real_plan() {
    let s = Session::new();
    let catalog = s.call(&["actions"], "", true);
    let actions = catalog["actions"].as_array().unwrap();
    assert_eq!(
        catalog["builtins"]["builtin.filter"]["freq_hz"]["maximum"],
        20000.
    );
    let mut examples = vec![];
    for op in [
        "mix", "bus", "route", "automate", "tempo", "master", "loop", "clip", "trim", "insert",
        "device",
    ] {
        let spec = actions.iter().find(|a| a["op"] == op).unwrap();
        assert!(spec["description"].is_string() && spec["fields"].is_object());
        examples.push(&spec["example"]);
    }
    let plan = s.call(
        &["plan", "in.rizz.json", "-"],
        &json!({"version":1,"actions":examples}).to_string(),
        true,
    );
    assert_eq!(plan["dry_run"], true);
    assert_eq!(
        plan["state"]["tracks"][0]["mix"]["cutoff"][1]["value"],
        8000.
    );
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
}

#[test]
fn trims_use_native_frames_and_preserve_the_full_midi_pattern() {
    let s = Session::new();
    let mut data = s.data("in.rizz.json");
    data["project"]["media"][0]["rate"] = json!(44100);
    fs::write(s.0.join("in.rizz.json"), data.to_string()).unwrap();
    let before = s.call(&["overview", "in.rizz.json"], "", true);
    assert!(before.get("media").is_none());
    assert!(before["tracks"][0]["clips"][0].get("midi").is_none());
    assert!(before["tracks"][1]["overview"]["start_ticks"].is_null());
    let recipe = json!({"version":1,"revision":before["revision"],"actions":[
        {"op":"clip","track":"Lead","clip":"Hook","source_offset_frames":17,"gain_db":-2.375,"fade_in_ticks":240,"fade_out_ticks":120,"fade_shape":"linear"},
        {"op":"trim","track":"Lead","clip":"Hook","edge":"start","delta_ticks":960},
        {"op":"trim","track":"Lead","clip":"Hook","edge":"end","delta_ticks":-2580}
    ]}).to_string();
    let plan = s.call(&["plan", "in.rizz.json", "-"], &recipe, true);
    let applied = s.call(&["apply", "in.rizz.json", "-", "out.rizz"], &recipe, true);
    assert_eq!(applied["state"], plan["state"]);
    let view = s.call(&["overview", "out.rizz"], "", true);
    let c = &view["tracks"][0]["clips"][0];
    assert_eq!(c["start_ticks"], 960);
    assert_eq!(c["source_offset_frames"], 22067);
    assert_eq!(c["gain_db"], -2.375);
    assert_eq!(c["fade_in_ticks"], 240);
    assert_eq!(c["fade_out_ticks"], 60);
    assert_eq!(c["fade_shape"], "linear");
    assert_eq!(view["overview"]["end_ticks"], 1260);
    assert_eq!(view["overview"]["note_count"], 1);
    assert_eq!(c["midi_summary"]["lowest_key"], 60);
    assert_eq!(c["midi_summary"]["tone"], "Silk");
    let muted = s.call(
        &["plan", "out.rizz", "-"],
        r#"{"version":1,"actions":[{"op":"clip","track":"Lead","clip":"Hook","gain_db":"-inf"}]}"#,
        true,
    );
    assert_eq!(muted["state"]["tracks"][0]["clips"][0]["gain_db"], "-inf");
}

fn beat_pair(s: &Session) -> Value {
    let mut data = s.data("in.rizz.json");
    let track = &mut data["project"]["tracks"][0];
    track["name"] = json!("Beat");
    let clips = track["clips"].as_array_mut().unwrap();
    clips[0]
        .as_object_mut()
        .unwrap()
        .remove("org.rizzdaw.pattern");
    clips[0]["name"] = json!("Beat 1");
    let mut second = clips[0].clone();
    second["name"] = json!("Beat 2");
    second["id"] = json!(ClipId::new());
    second["start_ticks"] = json!(3840);
    second["fade_in_ticks"] = json!(10);
    second["org.rizzdaw.rack"] = json!(rizz_engine::rack::Rack::preset("house").unwrap());
    clips.push(second);
    data
}

#[test]
fn crossfade_examples_link_by_identity_and_unlink_without_moving_or_losing_metadata() {
    let s = Session::new();
    let data = beat_pair(&s);
    fs::write(s.0.join("in.rizz.json"), data.to_string()).unwrap();
    let catalog = s.call(&["actions"], "", true);
    let example = |op| {
        &catalog["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["op"] == op)
            .unwrap()["example"]
    };
    let recipe = json!({"version":1,"actions":[example("crossfade")]}).to_string();
    let plan = s.call(&["plan", "in.rizz.json", "-"], &recipe, true);
    let out = s.call(
        &["apply", "in.rizz.json", "-", "linked.rizz.json"],
        &recipe,
        true,
    );
    assert_eq!(out["state"], plan["state"]);
    let saved = s.data("linked.rizz.json");
    let clips = &saved["project"]["tracks"][0]["clips"];
    assert_eq!(clips[1]["org.rizzdaw.crossfade.v1"], clips[0]["id"]);
    assert_eq!(clips[1]["start_ticks"], 3720);
    assert_eq!(clips[1]["fade_in_ticks"], 10);
    assert_eq!(clips[1]["future"], "retained");
    let view = s.call(&["overview", "linked.rizz.json"], "", true);
    let track = &view["tracks"][0];
    assert_eq!(track["clips"][1]["crossfade_from"], clips[0]["id"]);
    assert_eq!(track["overview"]["overlap_count"], 1);
    assert_eq!(track["overview"]["rack_clips"], 1);
    assert_eq!(track["clips"][1]["rack_summary"]["pads"][0]["hit_count"], 4);
    assert_eq!(view["overview"]["bars"], 2);
    assert_eq!(view["overview"]["rack_hit_count"], 15);
    let unlink = json!({"version":1,"actions":[example("uncrossfade")]}).to_string();
    s.call(
        &["apply", "linked.rizz.json", "-", "back.rizz.json"],
        &unlink,
        true,
    );
    let mut expected = data;
    expected["project"]["tracks"][0]["clips"][1]["start_ticks"] = json!(3720);
    assert_eq!(s.data("back.rizz.json"), expected);
}

#[test]
fn invalid_crossings_fail_at_the_action_without_publication() {
    let s = Session::new();
    let pair = beat_pair(&s);
    let link = json!({"op":"crossfade","track":"Beat","left":"Beat 1","right":"Beat 2","length_ticks":120});
    let reject = |data: &Value, action: &Value| {
        fs::write(s.0.join("in.rizz.json"), data.to_string()).unwrap();
        let result = s.apply(json!([{"op":"master","volume_db":-1},action]), false);
        assert_eq!(result["error"]["index"], 1);
        assert!(!s.0.join("out.rizz").exists());
    };
    for (field, value) in [
        ("left", json!("Beat 2")),
        ("length_ticks", json!(3840)),
        ("length_ticks", json!(0)),
    ] {
        let mut bad = link.clone();
        bad[field] = value;
        reject(&pair, &bad);
    }
    for (key, value) in [
        ("org.rizzdaw.pattern", json!({})),
        ("org.rizzdaw.crossfade.v1", json!(ClipId::new())),
        ("start_ticks", json!(3841)),
        ("source_offset_frames", json!(191999)),
    ] {
        let mut bad = pair.clone();
        bad["project"]["tracks"][0]["clips"][1][key] = value;
        reject(&bad, &link);
    }
    let mut overlap = pair.clone();
    let clips = overlap["project"]["tracks"][0]["clips"]
        .as_array_mut()
        .unwrap();
    clips[1]["start_ticks"] = json!(3720);
    let mut third = clips[1].clone();
    third["id"] = json!(ClipId::new());
    third["name"] = json!("Beat 3");
    third["start_ticks"] = json!(3800);
    clips.push(third);
    reject(&overlap, &link);
}

#[test]
fn guarded_batch_preserves_unknowns_and_reopens() {
    let s = Session::new();
    let before = s.data("in.rizz.json");
    let view = s.call(&["inspect", "in.rizz.json"], "", true);
    let digest = blake3::hash(&fs::read(s.0.join("in.rizz.json")).unwrap()).to_string();
    assert_eq!(view["revision"], digest);
    let lead = &view["tracks"][0];
    assert_eq!(lead["clips"][0]["midi"]["notes"][0]["key"], 60);
    assert_eq!(lead["mix"]["cutoff"], json!([]));
    let recipe = json!({"version":1,"revision":digest,"actions":[
        {"op":"mix","track":lead["id"],"name":"Voice","volume_db":-6,"mute":false,"solo":true,"pan":0.5},
        {"op":"bus","name":"All","role":"group"},{"op":"bus","name":"Delay","role":"echo"},
        {"op":"route","track":"Voice","output":"All","send":"Delay","duck_from":view["tracks"][1]["id"],"duck_db":6,"send_db":-20},
        {"op":"automate","track":"Voice","lane":"volume","points":[{"tick":42,"value":-60}]},
        {"op":"automate","track":"Voice","lane":"pan","points":[{"tick":0,"value":1}]},
        {"op":"automate","track":"Voice","lane":"cutoff","points":[{"tick":0,"value":20},{"tick":3840,"value":20000}]},
        {"op":"clip","track":"Voice","clip":lead["clips"][0]["id"],"start_ticks":960,"length_ticks":1920,"fade_in_ticks":240,"fade_out_ticks":120,"fade_shape":"linear","gain_db":3},
        {"op":"tempo","bpm":130},{"op":"master","volume_db":-4},{"op":"loop","enabled":true,"start_ticks":0,"end_ticks":7680},
        {"op":"insert","track":null,"type":"builtin.filter","params":{"mode":"notch"}},
        {"op":"device","track":null,"device":"builtin.filter","params":{"freq_hz":450},"enabled":false},
        {"op":"device","track":"Voice","device":lead["devices"][0]["id"],"enabled":false}
    ]});
    fs::write(s.0.join("recipe.json"), recipe.to_string()).unwrap();
    let result = s.call(
        &["apply", "in.rizz.json", "recipe.json", "copy.rizz.json"],
        "",
        true,
    );
    let after = s.call(&["inspect", "copy.rizz.json"], "", true);
    assert_eq!(after["revision"], result["revision"]);
    assert_eq!(after["tracks"], result["state"]["tracks"]);
    assert_eq!(after["master"]["devices"][0]["params"]["freq_hz"], 450.);
    assert_eq!(after["loop"]["end_ticks"], 7680);
    let voice = &after["tracks"][0];
    assert_eq!(voice["id"], lead["id"]);
    assert_eq!(voice["mix"]["output"], after["tracks"][3]["id"]);
    assert_eq!(voice["mix"]["send"], after["tracks"][4]["id"]);
    assert_eq!(voice["mix"]["cutoff"][1]["value"], 20000.);
    assert_eq!(voice["clips"][0]["fade_in_ticks"], 240);
    assert_eq!(voice["clips"][0]["midi"], lead["clips"][0]["midi"]);
    let copy = s.data("copy.rizz.json");
    for key in [
        "/future",
        "/project/extensions",
        "/project/media",
        "/project/tracks/0/future",
        "/project/tracks/0/clips/0/future",
        "/project/tracks/0/devices/0/future",
        "/project/tracks/0/devices/0/state_b64",
    ] {
        assert_eq!(copy.pointer(key).unwrap(), before.pointer(key).unwrap());
    }
    assert_eq!(s.data("in.rizz.json"), before);
    let clear = json!({"version":1,"actions":[{"op":"route","track":"Voice","output":null,"send":null,"duck_from":null},{"op":"automate","track":"Voice","lane":"cutoff","points":[]}]});
    let dry = s.call(&["plan", "copy.rizz.json", "-"], &clear.to_string(), true);
    let written = s.call(
        &["apply", "copy.rizz.json", "-", "out.rizz"],
        &clear.to_string(),
        true,
    );
    assert_eq!(dry["state"], written["state"]);
    let reopened = s.call(&["inspect", "out.rizz"], "", true);
    assert_eq!(reopened["tracks"][0]["mix"]["cutoff"], json!([]));
    assert!(reopened["tracks"][0]["mix"]["output"].is_null());
}

#[test]
fn compose_preserves_long_patterns_through_apply_and_reopen() {
    for bars in [17, 64] {
        let s = Session::new();
        let mut data = s.data("in.rizz.json");
        data["project"]["tracks"][0]["clips"][0]["org.rizzdaw.pattern"]["midi"]["bars"] =
            json!(bars);
        fs::write(s.0.join("in.rizz.json"), data.to_string()).unwrap();
        let action = |length| {
            json!({"op":"compose","track":"Lead","spec":{
            "style":"reese","section":"build","bars":length,"seed":1,"progression":[1]}})
        };
        if bars == 17 {
            let failed = s.apply(json!([action(18)]), false);
            assert_eq!(
                failed["error"]["message"],
                "keep the current pattern length of 17 bars"
            );
            assert!(!s.0.join("out.rizz").exists());
        }
        let applied = s.apply(json!([action(bars)]), true);
        let reopened = s.call(
            &["plan", "out.rizz", "-"],
            r#"{"version":1,"actions":[{"op":"mix","track":"Lead","pan":0.5}]}"#,
            true,
        );
        let midi = &reopened["state"]["tracks"][0]["clips"][0]["midi"];
        assert_eq!(midi, &applied["state"]["tracks"][0]["clips"][0]["midi"]);
        assert_eq!(midi["bars"], bars);
        let notes = midi["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2 * bars as usize);
        assert_eq!(notes.last().unwrap()["start"], (bars - 1) * 3840 + 3360);
        for pair in notes.windows(2) {
            if pair[0]["key"] == pair[1]["key"] {
                assert!(
                    pair[0]["start"].as_u64().unwrap() + pair[0]["duration"].as_u64().unwrap()
                        <= pair[1]["start"].as_u64().unwrap()
                );
            }
        }
    }
}

#[test]
fn uuid_selectors_never_redirect_midi_to_a_namesake() {
    let s = Session::new();
    let mut data = s.data("in.rizz.json");
    let tracks = &mut data["project"]["tracks"];
    let track_id = "4B2DA1C0-8863-50CB-81BA-7CAC5BDAD8C8";
    let clip_id = "93B8A4E9-0392-572F-B595-0006D9A9A24E";
    tracks[0]["id"] = json!(track_id.to_ascii_lowercase());
    tracks[0]["clips"][0]["id"] = json!(clip_id.to_ascii_lowercase());
    let mut sibling = tracks[0]["clips"][0].clone();
    sibling["id"] = json!(ClipId::new());
    sibling["name"] = json!(clip_id);
    tracks[0]["clips"].as_array_mut().unwrap().push(sibling);
    tracks[1]["name"] = json!(track_id);
    let missing = ClipId::new().to_string();
    tracks[0]["clips"][0]["name"] = json!(missing);
    let source = data.to_string();
    fs::write(s.0.join("in.rizz.json"), &source).unwrap();
    for (action, reason) in [
        (
            json!({"op":"clip","track":"Lead","clip":clip_id,"gain_db":-3}),
            "ambiguous clip",
        ),
        (
            json!({"op":"notes","track":"Lead","clip":clip_id,"notes":[]}),
            "ambiguous clip",
        ),
        (
            json!({"op":"compose","track":track_id,"spec":{"style":"arp"}}),
            "ambiguous track",
        ),
        (
            json!({"op":"notes","track":"Lead","clip":missing,"notes":[]}),
            "not found",
        ),
    ] {
        let error = s.apply(json!([action]), false);
        assert_eq!(error["error"]["index"], 0);
        assert!(
            error["error"]["message"].as_str().unwrap().contains(reason),
            "{error}"
        );
    }
    assert!(!s.0.join("out.rizz").exists());
    assert_eq!(
        fs::read_to_string(s.0.join("in.rizz.json")).unwrap(),
        source
    );

    // Compact UUIDs identify the original even though its name is misleading.
    let out = s.apply(
        json!([{"op":"notes","track":track_id.replace('-', ""),
        "clip":clip_id.replace('-', ""),"notes":[]}]),
        true,
    );
    let clips = &out["state"]["tracks"][0]["clips"];
    assert_eq!(clips[0]["midi"]["notes"], json!([]));
    assert_eq!(clips[1]["midi"]["notes"][0]["key"], 60);
}

#[test]
fn plan_and_apply_recheck_synth_budget_after_timing_changes() {
    let s = Session::new();
    let mut data = s.data("in.rizz.json");
    let clips = &mut data["project"]["tracks"][0]["clips"];
    let lead = clips[0].clone();
    let notes: Vec<_> = (48..80)
        .map(|key| json!({"key":key,"start":0,"duration":960,"velocity":96}))
        .collect();
    // Eight pads fill all 256 lanes; the lead starts just after them.
    let mut pads = Vec::new();
    for i in 0..8 {
        let mut pad = lead.clone();
        pad["name"] = json!(format!("Pad {i}"));
        pad["id"] = json!(ClipId::new());
        pad["org.rizzdaw.pattern"]["midi"]["notes"] = json!(notes);
        pads.push(pad);
    }
    pads.push(lead);
    pads[8]["start_ticks"] = json!(3840);
    *clips = Value::Array(pads);
    let check = |data: &Value, actions: Value, index: usize| {
        let source = data.to_string();
        fs::write(s.0.join("in.rizz.json"), &source).unwrap();
        let recipe = json!({"version":1,"actions":actions});
        let plan = s.call(&["plan", "in.rizz.json", "-"], &recipe.to_string(), false);
        assert_eq!(plan, s.apply(actions, false));
        assert_eq!(plan["error"]["code"], "invalid_action");
        assert_eq!(plan["error"]["index"], index);
        assert!(
            plan["error"]["message"]
                .as_str()
                .unwrap()
                .contains("256 concurrent"),
            "{plan}"
        );
        assert_eq!(
            fs::read_to_string(s.0.join("in.rizz.json")).unwrap(),
            source
        );
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    };
    let edit = json!({"op":"notes","track":"Lead","clip":"Hook","notes":notes});
    let overlap = json!({"op":"clip","track":"Lead","clip":"Hook","start_ticks":0});
    check(
        &data,
        json!([edit,overlap,{"op":"master","volume_db":-6}]),
        1,
    );
    check(&data, json!([overlap]), 0);
    // Extending the last short pad by one tick consumes the remaining lanes.
    let mut trimmed = data.clone();
    trimmed["project"]["tracks"][0]["clips"][0]["length_ticks"] = json!(3839);
    trimmed["project"]["tracks"][0]["clips"][8]["start_ticks"] = json!(3839);
    check(
        &trimmed,
        json!([{"op":"clip","track":"Lead","clip":"Pad 0","length_ticks":3840}]),
        0,
    );

    // A faster tempo pushes a delayed note into the earlier notes' releases.
    let clips = &mut data["project"]["tracks"][0]["clips"];
    clips[8]["start_ticks"] = json!(0);
    clips[7]["org.rizzdaw.pattern"]["midi"]["notes"][31]["start"] = json!(1500);
    let one = json!({"op":"notes","track":"Lead","clip":"Hook","notes":[notes[0]]});
    check(&data, json!([one,{"op":"tempo","bpm":999}]), 1);
    s.apply(json!([one,{"op":"tempo","bpm":120}]), true);
}

#[test]
fn indexed_rejections_are_atomic() {
    let s = Session::new();
    let original = fs::read(s.0.join("in.rizz.json")).unwrap();
    for bad in [
        json!({"op":"mix","track":"Kit","pan":0}),
        json!({"op":"mix","track":"Lead","mute":null}),
        json!({"op":"mix","track":"Lead","pan":1.01}),
        json!({"op":"mix","track":"Lead","muted":true}),
        json!({"op":"route","track":"Lead","output":"Lead"}),
        json!({"op":"route","track":"Lead","duck_from":"Lead"}),
        json!({"op":"automate","track":"Lead","lane":"cutoff","points":[{"tick":0,"value":19}]}),
        json!({"op":"automate","track":"Lead","lane":"pan","points":[{"tick":1,"value":1},{"tick":1,"value":0}]}),
        json!({"op":"automate","track":"Lead","lane":"pan","points":[{"tick":1,"value":0,"extra":1}]}),
        json!({"op":"loop","enabled":true}),
        json!({"op":"tempo","bpm":1000}),
        json!({"op":"clip","track":"Lead","clip":"Hook","fade_in_ticks":3000,"fade_out_ticks":2000}),
        json!({"op":"clip","track":"Lead","clip":"Hook","gain_db":24.0000001}),
        json!({"op":"clip","track":"Lead","clip":"Hook","source_offset_frames":192000}),
        json!({"op":"trim","track":"Lead","clip":"Hook","edge":"start","delta_ticks":-1}),
        json!({"op":"trim","track":"Lead","clip":"Hook","edge":"end","delta_ticks":-3840}),
        json!({"op":"trim","track":"Lead","clip":"Hook","edge":"end","delta_ticks":1000000000}),
        json!({"op":"uncrossfade","track":"Lead","clip":"Hook"}),
        json!({"op":"insert","track":null,"type":"builtin.filter","params":{"mode":1.5}}),
        json!({"op":"insert","track":"Lead","type":"builtin.filter","params":{"unknown":1}}),
        json!({"op":"device","track":null,"device":"missing","enabled":true}),
        json!({"op":"other"}),
        json!(42),
    ] {
        let response = s.apply(json!([{"op":"master","volume_db":-5},bad]), false);
        assert_eq!(response["error"]["index"], 1, "{response}");
        assert_eq!(response["error"]["code"], "invalid_action");
    }
    let duplicate = s.call(&["apply", "in.rizz.json", "-", "out.rizz"],
        r#"{"version":1,"actions":[{"op":"tempo","bpm":122},{"op":"insert","track":null,"type":"builtin.filter","params":{"q":2,"q":3}}]}"#,false);
    assert_eq!(duplicate["error"]["index"], 1);
    assert!(
        duplicate["error"]["message"]
            .as_str()
            .unwrap()
            .contains("duplicate")
    );
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    assert_eq!(fs::read(s.0.join("in.rizz.json")).unwrap(), original);
}

#[test]
fn stale_bounded_and_malformed_requests_fail_closed() {
    let s = Session::new();
    let action = json!({"op":"master","volume_db":0});
    for body in [
        "[1]".into(),
        "{".into(),
        json!({"version":1,"unknown":true,"actions":[action]}).to_string(),
        json!({"version":2,"actions":[action]}).to_string(),
        json!({"version":1,"actions":[]}).to_string(),
        json!({"version":1,"actions":vec![&action;129]}).to_string(),
    ] {
        let e = s.call(&["plan", "in.rizz.json", "-"], &body, false);
        assert_eq!(e["error"]["code"], "invalid_recipe");
    }
    let oversized = s.call(
        &["plan", "in.rizz.json", "-"],
        &"x".repeat(1_048_577),
        false,
    );
    assert_eq!(oversized["error"]["code"], "too_large");
    let stale = s.call(
        &["apply", "in.rizz.json", "-", "out.rizz"],
        &json!({"version":1,"revision":"00".repeat(32),"actions":[action]}).to_string(),
        false,
    );
    assert_eq!(stale["error"]["code"], "stale_revision");
    let mut data = s.data("in.rizz.json");
    data["schema_version"] = json!(999);
    fs::write(s.0.join("in.rizz.json"), data.to_string()).unwrap();
    assert_eq!(
        s.call(&["inspect", "in.rizz.json"], "", true)["read_only"],
        true
    );
    s.apply(json!([action]), false);
    assert!(!s.0.join("out.rizz").exists());
}

#[test]
fn plan_and_apply_refuse_stale_revision_and_read_only_without_writing() {
    let s = Session::new();
    let source = s.0.join("in.rizz.json");
    let original = fs::read(&source).unwrap();
    let revision = blake3::hash(&original).to_string();
    let request = |pin: &str| {
        json!({"version":1,"revision":pin,"actions":[{"op":"master","volume_db":-1}]}).to_string()
    };
    // A matching pin still plans; the same edit is refused when the pin is stale.
    let control = s.call(&["plan", "in.rizz.json", "-"], &request(&revision), true);
    assert_eq!(control["dry_run"], true);
    assert_eq!(control["source_revision"], revision);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    let stale = "0".repeat(64);
    let stale_body = request(&stale);
    for args in [
        &["plan", "in.rizz.json", "-"][..],
        &["apply", "in.rizz.json", "-", "out.rizz"][..],
    ] {
        let error = s.call(args, &stale_body, false);
        assert_eq!(error["error"]["code"], "stale_revision");
    }
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);

    // A newer schema is read-only even when the pin matches the inspected bytes.
    let mut newer = s.data("in.rizz.json");
    newer["schema_version"] = json!(999);
    let bytes = serde_json::to_vec(&newer).unwrap();
    let newer_path = s.0.join("newer.rizz.json");
    fs::write(&newer_path, &bytes).unwrap();
    let pinned = blake3::hash(&bytes).to_string();
    let view = s.call(&["inspect", "newer.rizz.json"], "", true);
    assert_eq!(view["read_only"], true);
    assert_eq!(view["revision"], pinned);
    let body = request(&pinned);
    let entries = fs::read_dir(&s.0).unwrap().count();
    for (args, output) in [
        (&["plan", "newer.rizz.json", "-"][..], "bad-plan.rizz"),
        (
            &["apply", "newer.rizz.json", "-", "bad-apply.rizz"][..],
            "bad-apply.rizz",
        ),
    ] {
        let error = s.call(args, &body, false);
        assert_eq!(error["error"]["code"], "invalid_project");
        assert_eq!(
            error["error"]["message"].as_str(),
            Some(rizz_persist::READ_ONLY_BANNER)
        );
        assert!(!s.0.join(output).exists());
    }
    assert_eq!(fs::read(&newer_path).unwrap(), bytes);
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), entries);
}

#[test]
fn never_replaces_a_file_or_relocates_media() {
    let s = Session::new();
    fs::write(s.0.join("out.rizz"), b"mine").unwrap();
    let actions = json!([{"op":"master","volume_db":-1}]);
    let error = s.apply(actions.clone(), false);
    assert_eq!(error["error"]["code"], "output_exists");
    assert_eq!(fs::read(s.0.join("out.rizz")).unwrap(), b"mine");
    fs::create_dir(s.0.join("nested")).unwrap();
    let recipe = json!({"version":1,"actions":actions}).to_string();
    for path in ["in.rizz.json", "nested/copy.rizz", "other.wav"] {
        s.call(&["apply", "in.rizz.json", "-", path], &recipe, false);
    }
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 3);
    assert_eq!(fs::read_dir(s.0.join("nested")).unwrap().count(), 0);
}

#[test]
fn rune_effects_catalog_and_compressed_round_trip_follow_the_registry() {
    let s = Session::new();
    let catalog = s.call(&["actions"], "", true);
    let enabled = rizz_dsp::available_builtins().any(|k| k == rizz_core::BuiltinKind::FreqShift);
    let mut actions = Vec::new();
    for (kind, params) in [
        (
            "builtin.freq_shift",
            json!({"mode":"ring","shift_hz":-75.5,"fine_hz":1.25,"carrier_hz":220.,"feedback":25.,"mix":50.}),
        ),
        (
            "builtin.transient",
            json!({"attack_db":-3.,"sustain_db":2.,"output_db":-4.,"mix":75.}),
        ),
        (
            "builtin.formant",
            json!({"mode":"comb","morph":0.75,"shift_st":3.,"resonance":0.5,"tuning":"note","frequency_hz":110.,"note":57.,"feedback":-0.5}),
        ),
    ] {
        let table = catalog["builtins"].get(kind);
        assert_eq!(table.is_some(), enabled, "{kind}");
        let action = json!({"op":"insert","track":null,"type":kind,"params":params});
        if enabled {
            let descs = table.unwrap().as_object().unwrap();
            assert_eq!(descs.len(), params.as_object().unwrap().len());
            assert!(
                params
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|k| descs.contains_key(k))
            );
            actions.push(action);
        } else {
            s.apply(json!([action]), false);
            s.apply(json!([{"op":"insert","track":null,"type":kind}]), false);
            assert!(!s.0.join("out.rizz").exists());
        }
    }
    if enabled {
        s.apply(json!(actions), true);
        let view = s.call(&["inspect", "out.rizz"], "", true);
        let chain = view["master"]["devices"].as_array().unwrap();
        assert_eq!(chain.len(), 3);
        // Recipes and persisted projects spell choices by token. The
        // inspector projects the decoded plain values used by the DSP.
        actions[0]["params"]["mode"] = json!(1.0);
        actions[2]["params"]["mode"] = json!(1.0);
        actions[2]["params"]["tuning"] = json!(1.0);
        for (device, action) in chain.iter().zip(actions) {
            assert_eq!(device["type"], action["type"]);
            assert_eq!(device["params"], action["params"]);
        }
    } else {
        let mut project = s.data("in.rizz.json");
        let id = DeviceId::new();
        let slot = json!({"type":"builtin.formant","id":id,"enabled":true,
            "params":{"mode":"comb","future":{"version":4}},"vendor":"keep"});
        project["project"]["master"]["devices"] = json!([slot]);
        fs::write(s.0.join("in.rizz.json"), project.to_string()).unwrap();
        s.apply(
            json!([{"op":"device","track":null,"device":id,"enabled":false}]),
            false,
        );
        assert!(!s.0.join("out.rizz").exists());
        s.call(
            &["apply", "in.rizz.json", "-", "copy.rizz.json"],
            &json!({"version":1,"actions":[{"op":"master","volume_db":-3}]}).to_string(),
            true,
        );
        assert_eq!(
            s.data("copy.rizz.json")["project"]["master"]["devices"][0],
            slot
        );
    }
}
