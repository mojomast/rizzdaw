//! Read-only snapshots of Forge portable sessions and self-contained v1 patches.
//! The browser holds a validated entry, never a mutable row index or a name
//! to resolve against the factory. Applying it needs no bank file access.

use super::*;
use rizz_dsp::forge::params::{DESCRIPTORS, DESTINATIONS, V1};
use rizz_engine::forge_live::{self, RecipeStateClass};
use rizz_engine::forge_patch::RecipeBanks;
use std::{collections::BTreeMap, fs, io::Read};

const MAX_ENTRIES: usize = 1024;
const MAX_FILES: usize = 256;
const MAX_BYTES: u64 = 192 * 1024; // forge_live::decode_session_state
const FORMATS: &str =
    "Expected a portable Forge session or a v1 Forge patch JSON object with version and set";

#[derive(Clone, Debug)]
pub struct UserPreset {
    path: PathBuf,
    name: String,
    recipe_state: RecipeStateClass,
    patch: Arc<str>,
}

impl UserPreset {
    /// Embedded preset identity, or the file stem for an unlabeled patch.
    /// A file stem is for display only; never invent a factory reference.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Raw patches and older sessions lack portable recipe revisions. Display
    /// Legacy as compatibility input, not proof of recipe parity.
    pub fn recipe_state(&self) -> RecipeStateClass {
        self.recipe_state
    }

    /// Validated Studio patch, including host overrides for portable sessions.
    pub fn patch_json(&self) -> &str {
        &self.patch
    }
}

#[derive(Debug, Default)]
pub struct UserBank {
    presets: Vec<UserPreset>,
    issues: Vec<String>,
}

impl UserBank {
    /// Poll with `try_recv`. Folder-level errors reject the entire scan: a
    /// truncated directory could hide a conflicting identity. Invalid files
    /// and all members of duplicate groups are excluded and listed in issues.
    pub fn scan(folder: PathBuf) -> std::io::Result<mpsc::Receiver<Result<Self, String>>> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("rune-forge-user-bank".into())
            .spawn(move || {
                let result = Self::load(&folder)
                    .map_err(|e| format!("Forge bank {}: {e:#}", folder.display()));
                let _ = tx.send(result);
            })?;
        Ok(rx)
    }

    pub fn presets(&self) -> &[UserPreset] {
        &self.presets
    }

    pub fn issues(&self) -> &[String] {
        &self.issues
    }

    fn load(folder: &Path) -> Result<Self> {
        let mut paths = Vec::new();
        for (index, entry) in fs::read_dir(folder)?.enumerate() {
            ensure!(
                index < MAX_ENTRIES,
                "Choose a folder with at most {MAX_ENTRIES} entries"
            );
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                ensure!(
                    paths.len() < MAX_FILES,
                    "Split the bank into folders of at most {MAX_FILES} JSON files"
                );
                paths.push(path);
            }
        }
        paths.sort();
        let mut bank = Self::default();
        let mut names = BTreeMap::<String, Vec<UserPreset>>::new();
        let mut tables = RecipeBanks::default();
        for path in paths {
            match read_preset(&path, &mut tables) {
                Ok(preset) => names
                    .entry(preset.name.to_lowercase())
                    .or_default()
                    .push(preset),
                Err(error) => bank.issues.push(format!("{}: {error:#}", path.display())),
            }
        }
        for group in names.into_values() {
            if group.len() == 1 {
                bank.presets.extend(group);
            } else {
                for preset in group {
                    bank.issues.push(format!(
                        "{}: duplicate Forge identity {:?}. Give each preset a unique name and rescan.",
                        preset.path.display(), preset.name
                    ));
                }
            }
        }
        Ok(bank)
    }
}

fn read_preset(path: &Path, tables: &mut RecipeBanks) -> Result<UserPreset> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file(),
        "Expected a regular JSON file, not a link or directory"
    );
    ensure!(metadata.len() <= MAX_BYTES, "Forge preset exceeds 192 KiB");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Forge preset exceeds 192 KiB"
    );
    // Probe only the top-level keys. Always validate the original bytes, not
    // a reserialized map. Even null or partial envelope fields commit us to
    // the portable decoder; never recover a different sound from a stray set.
    let keys: BTreeMap<String, serde::de::IgnoredAny> =
        serde_json::from_slice(&bytes).context(FORMATS)?;
    let (raw, host, recipe_state) = if ["patch", "params", "recipes"]
        .iter()
        .any(|key| keys.contains_key(*key))
    {
        ensure!(
            keys.keys()
                .all(|key| matches!(key.as_str(), "version" | "patch" | "params" | "recipes")),
            "Unsupported or mixed format. {FORMATS}. Keep session controls inside the embedded patch."
        );
        let state = forge_live::decode_session_state(&bytes)
            .context("Check the portable Forge session, parameters and recipe identities")?;
        (state.patch_json, Some(state.params), state.recipe_state)
    } else {
        ensure!(keys.contains_key("set"), "{FORMATS}");
        (String::from_utf8(bytes)?, None, RecipeStateClass::Legacy)
    };
    // The envelope decoder validates recipe identities, not every scalar or
    // route. Bind the original string before Value can discard repeated keys
    // or a host override can mask a malformed saved control.
    tables
        .bind(&raw)
        .map_err(anyhow::Error::msg)
        .context("Invalid Forge patch")?;
    let mut patch: Value = serde_json::from_str(&raw)?;
    ensure!(patch["set"].is_object(), "Expected a Forge control map");
    // Serde can decode a positional sequence as a struct. Studio edits
    // matrix assignments by field name, so require the named wire shape.
    ensure!(
        patch.get("route").is_none_or(|rows| rows
            .as_array()
            .is_some_and(|rows| rows.iter().all(Value::is_object))),
        "Expected named Forge matrix assignments"
    );
    let name = patch["preset"]
        .as_str()
        .or_else(|| path.file_stem()?.to_str())
        .context("Give the unlabeled patch a UTF-8 file name")?;
    ensure!(
        live::valid_label(name),
        "Use a nonblank Forge name of at most 64 characters without surrounding spaces or controls"
    );
    let name = name.to_owned();
    if let Some(params) = host {
        let base = forge_live::patch_parameters(&raw);
        // PROGRAM is a host selector, not a reason to reload the factory. The
        // performance lanes are transient and cannot be embedded in a Studio slot.
        ensure!(
            params[forge_live::WHEEL..forge_live::PROGRAM]
                == base[forge_live::WHEEL..forge_live::PROGRAM],
            "Reset wheel, pressure, bend, pedal and note switches before exporting this preset"
        );
        for (i, descriptor) in DESCRIPTORS.iter().take(DESTINATIONS).enumerate() {
            if params[i] != base[i] {
                patch["set"][descriptor.key] = json!(params[i]);
            }
        }
    }
    let canonical = patch.to_string();
    tables.bind(&canonical).map_err(anyhow::Error::msg)?;
    Ok(UserPreset {
        path: path.into(),
        name,
        recipe_state,
        patch: canonical.into(),
    })
}

/// Map the portable bases into the destination's actual manual controls.
/// Keep existing routing, labels, automation and unmapped controls intact.
/// An incompatible custom sweep must not silently clamp the imported sound.
pub(super) fn prepare_rack(
    doc: &Document,
    owner: TrackId,
    patch: &str,
    factory: bool,
) -> Result<Document> {
    let track = doc.track(owner).context("Missing Forge track")?;
    RackInputs::read(track).map_err(anyhow::Error::msg)?;
    let Some(mut rack) = MusicRack::read(track).map_err(anyhow::Error::msg)? else {
        return Ok(doc.clone());
    };
    if rack.bypass {
        return Ok(doc.clone());
    }
    let params = forge_live::patch_parameters(patch);
    let mut data = fields(track).map_err(anyhow::Error::msg)?;
    let stock = data
        .get(RACK_KEY)
        .and_then(stock_ranges)
        .filter(|_| rack == default_rack(rack.macros));
    // Explicit sound replacement restores the portable bases through the
    // destination's existing mappings. A manual override of the *old* sound
    // is not an automation lane. Incremental edits use live::patch_rack.
    let protected = protected_macros(track, false, &rack)?;
    // 13 factory cutoffs and one glide exceed the historic knob sweeps.
    // Never rescale an existing automation lane or reinterpret custom maps.
    if let Some((wide, second, glide)) = stock {
        let cutoff = DESCRIPTORS[0]
            .denormalize(params[0])
            .context("Invalid cutoff")?;
        let expand = factory && !wide && !(80.0..=8000.0).contains(&cutoff) && !protected[0];
        let slide = params[6] * FULL_GLIDE_END > glide && !protected[6];
        if expand || slide {
            data.insert(
                RACK_KEY.into(),
                stock_mappings(
                    wide || expand,
                    second,
                    if slide { FULL_GLIDE_END } else { glide },
                ),
            );
        }
    }
    // RackInputs already validated the map and unique destinations. One
    // macro may own several destinations; their required values must agree.
    let mappings = data
        .get(RACK_KEY)
        .and_then(|v| v["mappings"].as_array())
        .context("Missing Forge mappings")?;
    let mut assigned = [None; 8];
    for mapping in mappings {
        let number = mapping["macro"]
            .as_u64()
            .filter(|n| (1..=8).contains(n))
            .context("Invalid macro number")? as usize;
        let target = mapping["target"]
            .as_str()
            .and_then(|key| key.strip_prefix("forge."))
            .context("Invalid rack target")?;
        let index = usize::from(
            V1::destination(target)
                .context("Invalid Forge destination")?
                .0,
        );
        let desc = &DESCRIPTORS[index];
        let endpoint = |key: &str| {
            mapping[key]
                .as_f64()
                .and_then(|v| desc.normalize(v))
                .context("Invalid macro range")
        };
        let start = endpoint("start")?;
        let end = endpoint("end")?;
        ensure!(
            (start.min(end)..=start.max(end)).contains(&params[index]),
            "{target} is outside macro {number}'s range. Widen the mapping or choose another track."
        );
        // Validate before narrowing: values just beyond the upper boundary
        // can otherwise round down to 1.0 and appear representable.
        let value = ((params[index] - start) / (end - start)) as f32;
        ensure!(value.is_finite(), "Invalid macro range");
        let previous = assigned[number - 1].replace(value);
        ensure!(
            previous.is_none_or(|prior| prior == value),
            "Macro {number} needs conflicting values. Unlink its destinations or choose another track."
        );
        if !protected[number - 1] {
            rack.macros[number - 1] = value;
        }
    }
    data.insert(MusicRack::KEY.into(), serde_json::to_value(rack)?);
    let updated = pack(track, data);
    RackInputs::read(&updated).map_err(anyhow::Error::msg)?;
    replace_track(doc, owner, updated)
}

/// A first instrument has no saved knob sweeps to preserve. Choose stock
/// ranges that contain the captured sound before assigning its bases.
/// Existing racks and mapped automation keep their original endpoints.
fn first_user_rack(doc: &Document, owner: TrackId, patch: &str) -> Result<Document> {
    let track = doc.track(owner).context("Missing MIDI destination")?;
    let fields_before = fields(track).map_err(anyhow::Error::msg)?;
    let candidate = install_default_rack(
        doc,
        owner,
        initial_macro_values(&serde_json::from_str(patch)?),
    )?;
    if fields_before.contains_key(MusicRack::KEY) || fields_before.contains_key(RACK_KEY) {
        return Ok(candidate);
    }
    let installed = candidate.track(owner).context("Missing new Forge rack")?;
    let inputs = RackInputs::read(installed)
        .map_err(anyhow::Error::msg)?
        .context("Missing stock controls")?;
    let rack = MusicRack::read(installed)
        .map_err(anyhow::Error::msg)?
        .context("Missing new Forge controls")?;
    let protected = protected_macros(installed, false, &rack)?;
    let values = forge_live::patch_parameters(patch);
    let needs_range = |index: usize| -> Result<bool> {
        let (_, start, end) = inputs
            .single_control(index + 1)
            .context("Invalid stock filter mapping")?;
        Ok(!protected[index] && !(start..=end).contains(&values[index]))
    };
    let (first, second) = (needs_range(0)?, needs_range(1)?);
    if !first && !second {
        return Ok(candidate);
    }
    let mut data = fields(installed).map_err(anyhow::Error::msg)?;
    data.insert(
        RACK_KEY.into(),
        stock_mappings(first, second, DEFAULT_GLIDE_END),
    );
    replace_track(&candidate, owner, pack(installed, data))
}

impl DocumentController {
    /// Apply the captured sound to the selected live MIDI track, or install
    /// its first instrument on ordinary editable MIDI. No compatibility print
    /// conversion, external preset reference, or intermediate history entry.
    pub fn assign_user_preset(&mut self, track: TrackId, preset: &UserPreset) -> Result<()> {
        self.ensure_forge_editable(track)?;
        let doc = self.project();
        let owner = doc.track(track).context("Select a MIDI track")?;
        let (candidate, id) = if live::checked_marker(owner)? {
            let slot = owner
                .native_instrument()
                .context("Unverified live Forge instrument")?;
            ensure!(slot.enabled, "Enable Forge before choosing a user preset");
            ((**doc).clone(), slot.id)
        } else {
            ensure!(!has_forge(owner), "Select editable MIDI, not a Forge print");
            retained::check_assignment(owner)?;
            (
                first_user_rack(doc, track, preset.patch_json())?,
                DeviceId::new(),
            )
        };
        let edited = prepare_rack(&candidate, track, preset.patch_json(), false)?;
        let slot = NativeInstrumentSlot {
            id,
            enabled: true,
            patch_json: preset.patch_json().into(),
        };
        self.commit_live_named(
            edited,
            track,
            slot,
            format!("Assign user Forge preset {}", preset.name()),
            live::NameEdit::Select(preset.name()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizzdaw_cli::Staging;
    use std::time::Duration;

    fn session(name: &str, class: RecipeStateClass) -> Result<String> {
        let patch = json!({"version":1,"preset":name,"set":{
            "osc1.table":"Basic","osc1.pos":0.2,"filter1.resonance":0.42
        },"route":[{"slot":3,"source":"velocity","dest":"osc1.pos","depth":0.2}]})
        .to_string();
        let mut params = forge_live::patch_parameters(&patch);
        params[2] = 0.75;
        params[6] = 0.5;
        Ok(forge_live::encode_session_state(&patch, params, class)?)
    }

    fn scan(path: &Path) -> Result<UserBank> {
        UserBank::scan(path.into())?
            .recv_timeout(Duration::from_secs(20))?
            .map_err(anyhow::Error::msg)
    }

    #[test]
    fn forge_naming_user_patch_stem_survives_pin_and_reopen_without_factory_reference() -> Result<()>
    {
        let dir = Staging::new(&std::env::temp_dir())?;
        let file = dir.path().join("My Reed.json");
        fs::write(&file, r#"{"version":1,"set":{"osc1.pos":0.125}}"#)?;
        let bank = scan(dir.path())?;
        let preset = bank.presets().first().context("Missing user preset")?;
        fs::remove_file(file)?;
        let song = DocumentController::create(&dir.path().join("Song.rizz"))?;
        let mut ctl = DocumentController::open(song, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        ctl.assign_user_preset(id, preset)?;
        assert_eq!(ctl.project().track(id).unwrap().name(), "My Reed");
        ctl.rename_track(id, "Melody")?;
        ctl.assign_live_preset(id, "Ballast")?;
        ctl.assign_user_preset(id, preset)?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let track = reopened.project().track(id).unwrap();
        assert_eq!(track.name(), "Melody");
        assert_eq!(instrument_name(track).as_deref(), Some("My Reed"));
        assert_eq!(
            patch_preset(&track.native_instrument().unwrap().patch_json),
            None
        );
        Ok(())
    }

    #[test]
    fn mixed_bank_keeps_raw_labels_and_controls_without_factory_expansion() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let folder = dir.path();
        let custom = json!({"version":1,"preset":"User / Réed","set":{"osc1.pos":0.125},
            "route":[{"slot":3,"source":"velocity","dest":"osc1.pos","depth":0.2}]});
        let stock_label = json!({"version":1,"preset":"Wobble 1/8T","set":{"osc1.level":0.25}});
        fs::write(folder.join("custom.JSON"), custom.to_string())?;
        fs::write(folder.join("changed.json"), stock_label.to_string())?;
        fs::write(folder.join("Ballast.json"), r#"{"version":1,"set":{}}"#)?;
        fs::write(
            folder.join("session.json"),
            session("Portable", RecipeStateClass::Exact)?,
        )?;
        let bank = scan(folder)?;
        assert!(bank.issues().is_empty(), "{:?}", bank.issues());
        let [unnamed, portable, reed, modified] = bank.presets() else {
            anyhow::bail!("Expected four sounds");
        };
        assert_eq!(unnamed.name(), "Ballast");
        assert_eq!(patch_preset(unnamed.patch_json()), None);
        assert_eq!(portable.recipe_state(), RecipeStateClass::Exact);
        assert_eq!(patch_control(portable.patch_json(), "osc1.pos"), Some(0.75));
        for (sound, expected) in [(reed, custom), (modified, stock_label)] {
            assert_eq!(sound.recipe_state(), RecipeStateClass::Legacy);
            assert_eq!(Some(sound.name()), expected["preset"].as_str());
            assert_eq!(serde_json::from_str::<Value>(sound.patch_json())?, expected);
        }
        let song = DocumentController::create(&folder.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(song, true)?;
        let track = ctl.add_forge_track("Wobble 1/8T")?;
        let stock = ctl.project().clone();
        let original = stock.track(track).unwrap();
        ctl.assign_user_preset(track, modified)?;
        ctl.assign_user_preset(track, reed)?;
        let saved = folder.join("Saved.rizz");
        ctl.save_as(&saved)?;
        let reopened = project::load(&saved)?;
        let owner = reopened.document.track(track).unwrap();
        let slot = owner.native_instrument().unwrap();
        assert_eq!(owner.name(), "User / Réed");
        assert_eq!(slot.id, original.native_instrument().unwrap().id);
        assert_eq!(owner.clips(), original.clips());
        assert_eq!(slot.patch_json, reed.patch_json());
        assert_eq!(
            forge_rack(owner)
                .map_err(anyhow::Error::msg)?
                .unwrap()
                .macros[2],
            0.125
        );
        Ok(())
    }

    #[test]
    fn raw_import_rejects_other_formats_duplicates_and_ambiguous_envelopes() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = dir.path().join("bad.json");
        let mut tables = RecipeBanks::default();
        let mut mixed: Value =
            serde_json::from_str(&session("Portable", RecipeStateClass::Exact)?)?;
        mixed["set"] = json!({"osc1.pos":0.25});
        let mixed = mixed.to_string();
        let oversized = format!(r#"{{"version":1,"set":{{}}}}{}"#, " ".repeat(128 * 1024));
        for (bad, why) in [
            (r#"{"version":1,"preset":"Wobble 1/8T"}"#, "version and set"),
            (
                r#"{"version":1,"preset":"Missing Reed","set":{}}"#,
                "no embedded settings",
            ),
            (
                r#"{"version":1,"patch":"{\"version\":1,\"preset\":\"Missing Reed\",\"set\":{}}","params":[0.5]}"#,
                "portable Forge",
            ),
            (r#"{"name":"Reed","controls":{}}"#, "version and set"),
            (r#"{"version":2,"set":{}}"#, "unsupported"),
            (r#"{"version":1,"set":{"osc1.pos":2}}"#, "osc1.pos"),
            (
                r#"{"version":1,"set":{"osc1.table":"Missing"}}"#,
                "unknown table",
            ),
            (
                r#"{"version":1,"set":{"macro1":0,"macro\u0031":1}}"#,
                "duplicate",
            ),
            (
                r#"{"version":1,"set":{},"route":[[1,"key","velocity","osc1.pos",1]]}"#,
                "named Forge",
            ),
            (
                r#"{"version":1,"set":{},"p\u0061tch":null}"#,
                "portable Forge",
            ),
            (r#"{"version":1,"set":{},"params":[]}"#, "portable Forge"),
            (r#"{"version":1,"set":{},"recipes":{}}"#, "portable Forge"),
            (
                r#"{"version":1,"patch":"{\"version\":1,\"set\":{}}","params":[],"params":[]}"#,
                "portable Forge",
            ),
            (mixed.as_str(), "portable Forge"),
            (oversized.as_str(), "128 KiB"),
        ] {
            fs::write(&path, bad)?;
            let error = read_preset(&path, &mut tables).unwrap_err();
            assert!(format!("{error:#}").contains(why), "{why}: {error:#}");
        }
        Ok(())
    }

    #[test]
    fn scan_rejects_ambiguous_names_bad_recipes_and_masked_controls() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let folder = dir.path();
        let exact = session("User reed", RecipeStateClass::Exact)?;
        fs::write(folder.join("one.JSON"), &exact)?;
        fs::write(
            folder.join("two.json"),
            session("Legacy reed", RecipeStateClass::Legacy)?,
        )?;
        for (file, name) in [("a", "Clash"), ("b", "clash"), ("blank", "  ")] {
            fs::write(
                folder.join(format!("{file}.json")),
                session(name, RecipeStateClass::Exact)?,
            )?;
        }
        let mut bad: Value = serde_json::from_str(&exact)?;
        bad["recipes"]["osc2"]["revision"] = json!(0);
        fs::write(folder.join("wrong-revision.json"), bad.to_string())?;
        let mut bad: Value = serde_json::from_str(&exact)?;
        bad["patch"] = json!(r#"{"version":1,"preset":"Bad","set":{"osc1.pos":2}}"#);
        fs::write(folder.join("masked.json"), bad.to_string())?;
        fs::write(folder.join("huge.json"), vec![0; MAX_BYTES as usize + 1])?;
        fs::write(folder.join("not-a-session.txt"), "ignored")?;
        let bank = scan(folder)?;
        assert_eq!(bank.presets().len(), 2, "{:?}", bank.issues());
        assert_eq!(bank.presets()[0].recipe_state(), RecipeStateClass::Legacy);
        assert_eq!(bank.presets()[1].recipe_state(), RecipeStateClass::Exact);
        assert_eq!(bank.issues().len(), 6);
        assert_eq!(
            bank.issues()
                .iter()
                .filter(|s| s.contains("duplicate Forge identity"))
                .count(),
            2
        );
        assert!(
            bank.issues()
                .iter()
                .any(|s| s.contains("masked.json") && s.contains("osc1.pos"))
        );
        assert_eq!(fs::read_to_string(bank.presets()[1].path())?, exact);
        Ok(())
    }

    #[test]
    fn unnamed_sessions_use_the_stem_only_for_display_and_reject_held_controls() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let patch = r#"{"version":1,"set":{"osc1.pos":0.25}}"#;
        let mut params = forge_live::patch_parameters(patch);
        let session =
            |values| forge_live::encode_session_state(patch, values, RecipeStateClass::Exact);
        fs::write(dir.path().join("Ballast.json"), session(params)?)?;
        params[forge_live::SUSTAIN] = 1.;
        fs::write(dir.path().join("Pedal.json"), session(params)?)?;
        let bank = scan(dir.path())?;
        assert_eq!(bank.presets().len(), 1);
        let preset = &bank.presets()[0];
        assert_eq!(preset.name(), "Ballast");
        assert_eq!(patch_preset(preset.patch_json()), None);
        assert_eq!(patch_control(preset.patch_json(), "osc1.pos"), Some(0.25));
        assert_eq!(bank.issues().len(), 1);
        assert!(bank.issues()[0].contains("pedal"));
        Ok(())
    }

    #[test]
    fn oversized_folder_is_not_published_as_a_partial_bank() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        for i in 0..=MAX_FILES {
            fs::write(dir.path().join(format!("{i}.json")), "{}")?;
        }
        assert!(
            scan(dir.path())
                .unwrap_err()
                .to_string()
                .contains("Split the bank")
        );
        Ok(())
    }

    #[test]
    fn portable_precision_is_stable_and_rejects_values_just_beyond_the_sweep() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = dir.path().join("host.json");
        let mut body: Value = serde_json::from_str(&session("Host", RecipeStateClass::Exact)?)?;
        let song = DocumentController::create(&dir.path().join("Song.rizz"))?;
        let mut ctl = DocumentController::open(song, true)?;
        let id = ctl.add_forge_track("Ballast")?;
        let before = ctl.project().clone();
        // A host value above 8 kHz whose inverse would round to 1.0f32.
        let high = DESCRIPTORS[0].normalize(8000.).unwrap();
        body["params"][0] = json!(high + 1e-10);
        fs::write(&path, body.to_string())?;
        let outside = scan(dir.path())?;
        let err = ctl
            .assign_user_preset(id, &outside.presets()[0])
            .unwrap_err();
        assert!(err.to_string().contains("filter1.cutoff"));
        assert!(Arc::ptr_eq(ctl.project(), &before));
        let requested = 0.20370666377598745;
        body["params"][0] = json!(requested);
        fs::write(&path, body.to_string())?;
        let valid = scan(dir.path())?;
        ctl.assign_user_preset(id, &valid.presets()[0])?;
        let values = ctl.music_rack(id)?.unwrap().macros;
        let low = DESCRIPTORS[0].normalize(80.).unwrap();
        let actual = low + (high - low) * f64::from(values[0]);
        assert!((actual - requested).abs() < 1e-8);
        fs::remove_file(path)?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.music_rack(id)?.unwrap().macros, values);
        assert_eq!(
            reopened.project().track(id).unwrap().native_instrument(),
            ctl.project().track(id).unwrap().native_instrument()
        );
        Ok(())
    }

    #[test]
    fn captured_extremes_leave_custom_and_automated_racks_unchanged() -> Result<()> {
        use rizz_engine::automation::{Point, Shape};

        for (name, number) in [("Crosswalk", 1), ("Scoreboard", 1), ("Long Chute", 7)] {
            let dir = Staging::new(Path::new(env!("CARGO_MANIFEST_DIR")))?;
            let factory = rizz_dsp::forge::presets::find(name).unwrap();
            let mut patch: Value = serde_json::from_str(&factory.patch_json())?;
            patch["preset"] = json!(format!("Captured {name}"));
            let raw = patch.to_string();
            let session = forge_live::encode_session_state(
                &raw,
                forge_live::patch_parameters(&raw),
                RecipeStateClass::Legacy,
            )?;
            fs::write(dir.path().join("Captured.json"), session)?;
            let bank = scan(dir.path())?;
            let [sound] = bank.presets() else {
                anyhow::bail!("{name}: {:?}", bank.issues())
            };
            let path = DocumentController::create(&dir.path().join("Song.rizz"))?;
            let mut ctl = DocumentController::open(path, true)?;
            let custom = ctl.add_forge_track("Ballast")?;
            let owner = ctl.project().track(custom).unwrap();
            let slot = owner.native_instrument().unwrap().clone();
            let mut data = fields(owner).map_err(anyhow::Error::msg)?;
            let mappings = &mut data.get_mut(RACK_KEY).unwrap()["mappings"];
            mappings[0]["start"] = json!(100.);
            mappings[6]["end"] = json!(0.2);
            let edited = replace_track(ctl.project(), custom, pack(owner, data))?;
            ctl.commit_live_edit(edited, custom, slot, "Custom sweeps".into())?;

            let automated = ctl.add_forge_track("Ballast")?;
            ctl.edit_rack_macro_lane(
                automated,
                number,
                None,
                Some(Point {
                    tick: 0,
                    value: 0.45,
                    shape: Shape::Step,
                }),
            )?;
            // Keep a real redo branch so a rejected edit cannot silently clear it.
            let before = ctl.project().clone();
            ctl.rename_track(automated, "Lead")?;
            let future = ctl.project().clone();
            assert!(ctl.undo()? && Arc::ptr_eq(ctl.project(), &before));
            let depth = ctl.undo_stack().undo_len();
            let revision = ctl.document_revision();
            assert_eq!(ctl.undo_stack().redo_len(), 1);
            for (kind, track) in [("custom", custom), ("automated", automated)] {
                let error = ctl.assign_user_preset(track, sound).unwrap_err();
                let target = DESCRIPTORS[number - 1].key;
                assert!(
                    error.to_string().contains(target),
                    "{kind} {name}: {error:#}"
                );
                assert!(Arc::ptr_eq(ctl.project(), &before));
                assert_eq!(ctl.document_revision(), revision);
                assert_eq!(ctl.undo_stack().undo_len(), depth);
                assert_eq!(ctl.undo_stack().redo_len(), 1);
            }
            assert!(ctl.redo()? && Arc::ptr_eq(ctl.project(), &future));
        }
        Ok(())
    }

    #[test]
    fn captured_sound_keeps_midi_slot_and_one_step_undo_after_bank_disappears() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = dir.path().join("reed.json");
        fs::write(&path, session("User reed", RecipeStateClass::Exact)?)?;
        let bank = scan(dir.path())?;
        let sound = bank.presets().first().context("No captured sound")?;
        fs::remove_file(&path)?;
        let song = DocumentController::create(&dir.path().join("Song.rizz"))?;
        let mut ctl = DocumentController::open(song, true)?;
        let track = ctl.project().tracks()[0].id();
        let clip = ctl.append_midi(track)?;
        let empty = ctl
            .project()
            .track(track)
            .unwrap()
            .clip(clip)
            .unwrap()
            .clone();
        ctl.add_note(&empty, 0, 67, 91)?;
        let plain = ctl.project().clone();
        ctl.assign_user_preset(track, sound)?;
        assert!(live_midi(ctl.project().track(track).unwrap()));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&plain, ctl.project()));

        ctl.assign_live_preset(track, "Wobble 1/8T")?;
        let before = ctl.project().clone();
        let old = before.track(track).unwrap();
        let depth = ctl.undo_stack().undo_len();
        // A 20 Hz cutoff cannot be represented by the active 80–8000 Hz
        // sweep. Do not clamp it or publish a partially changed rack.
        let mut outside: Value = serde_json::from_str(&session("Low", RecipeStateClass::Exact)?)?;
        outside["params"][0] = json!(0.0);
        fs::write(&path, outside.to_string())?;
        let other = scan(dir.path())?;
        let low = other.presets().first().context("Missing low preset")?;
        let error = ctl.assign_user_preset(track, low).unwrap_err();
        assert!(error.to_string().contains("filter1.cutoff"), "{error}");
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        fs::remove_file(&path)?;
        ctl.assign_user_preset(track, sound)?;
        let after = ctl.project().clone();
        let updated = after.track(track).unwrap();
        let slot = updated.native_instrument().unwrap();
        assert_eq!(slot.id, old.native_instrument().unwrap().id);
        assert!(Arc::ptr_eq(
            updated.clip(clip).unwrap(),
            old.clip(clip).unwrap()
        ));
        assert_eq!(after.media(), before.media());
        assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
        let patch: Value = serde_json::from_str(&slot.patch_json)?;
        assert_eq!(patch["preset"], "User reed");
        assert_eq!(patch["set"]["osc1.pos"], 0.75);
        assert_eq!(patch["set"]["filter1.resonance"], 0.42);
        assert_eq!(patch["route"][0]["slot"], 3);
        let rack = forge_rack(updated).map_err(anyhow::Error::msg)?.unwrap();
        assert_eq!(rack.macros[2], 0.75);
        assert_eq!(rack.macros[6], 0.5);
        assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()? && Arc::ptr_eq(&after, ctl.project()));
        let saved = dir.path().join("Saved.rizz");
        ctl.save_as(&saved)?;
        let reopened = project::load(&saved)?;
        let owner = reopened.document.track(track).unwrap();
        assert_eq!(owner.native_instrument(), Some(slot));
        assert_eq!(owner.clip(clip), old.clip(clip));
        ctl.set_track_locked(track, true)?;
        let locked = ctl.project().clone();
        assert!(ctl.assign_user_preset(track, sound).is_err());
        assert!(Arc::ptr_eq(&locked, ctl.project()));
        Ok(())
    }
}
