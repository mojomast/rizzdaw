//! Save a copy of the open patch. The editor owns the request: closing it
//! drops both the dialog identity and any unpublished worker's permission.
use super::{Studio, Target, Tokens, dock::Dock, editor::Editor, fx, surface};
use anyhow::{Context, Result, ensure};
use rizz_engine::forge_live::{self, RecipeStateClass};
use rizz_vm::forge::{Draft, Preset, browser::custom_preset_from_draft};
use rizzdaw_cli::Staging;
use rizzdaw_rune::controller::forge::user_bank::UserBank;
use rune::{El, FileDialogOptions, Tx};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::Duration,
};

const KEY: &str = "forge-save-user-preset";
const HELP: &str = "Save controls and modulation to a new JSON file. Import its folder in User presets. The destination rack must support the saved ranges. Excludes performance mappings, rack overrides, automation, Shaper, effects and MIDI. Recipe revisions are unavailable (legacy).";

#[derive(Default)]
pub(super) struct State {
    // Even reopening the same slot at edit zero must retire old callbacks.
    identity: Arc<()>,
    pending: Option<Pending>,
}

struct Pending {
    source: Source,
    // None while the native chooser owns the request.
    job: Option<mpsc::Receiver<Reply>>,
}

impl State {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}

// Once publication is authorized the outcome belongs to Studio, even if
// the musician closes the editor or starts working on a different sound.
pub(super) struct Publication(mpsc::Receiver<Reply>);

#[derive(Clone)]
struct Source {
    identity: Arc<()>,
    session: rizz_core::ProjectId,
    target: Target,
    revision: u64,
    edit: u64,
}

impl Source {
    fn capture(s: &Studio, e: &Editor) -> Self {
        Self {
            identity: e.preset_save.identity.clone(),
            session: s.session_id,
            target: e.draft.target(),
            revision: s.song.ctl.document_revision(),
            edit: e.draft.edit_revision(),
        }
    }

    fn owns(&self, s: &Studio) -> bool {
        self.session == s.session_id
            && s.forge
                .editor
                .as_ref()
                .is_some_and(|e| Arc::ptr_eq(&self.identity, &e.preset_save.identity))
    }

    fn current(&self, s: &Studio) -> bool {
        self.owns(s)
            && self.revision == s.song.ctl.document_revision()
            && s.forge
                .editor
                .as_ref()
                .is_some_and(|e| e.draft.edit_revision() == self.edit)
            && surface::available(s, self.target)
            && s.prompt.is_none()
            && !s.song.ctl.undo_stack().in_gesture()
            && !s.record.active()
            && !s.midiin.active()
            && !s.automation.active()
    }
}

pub(super) fn button(s: &Studio, e: &Editor, t: Tokens, dock: Option<&Dock>) -> El {
    let source = Source::capture(s, e);
    let busy = super::saving_preset(s);
    let enabled = !busy && source.current(s);
    let face = fx::button(
        t, KEY, if busy { "Saving…" } else { "Save preset…" }, 104., false, enabled, |_| {},
    )
    .label(if busy { "Saving user preset" } else { "Save user preset" })
    .help(if busy || enabled {
        HELP
    } else {
        "Finish the control edit, comparison or take and open a current Forge draft to save a preset."
    });
    if !enabled {
        return face;
    }
    let press = move |s: &mut Studio, tx: &mut Tx| choose(s, tx, &source);
    match dock {
        Some(dock) => dock.button(face, KEY, press),
        None => face.press_on_return().on_press(press),
    }
}

fn suggested_name(sound: &str) -> String {
    let title: String = sound
        .chars()
        .take(40)
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    format!("Forge {}-{}.json", title.trim(), &nonce[..8])
}

fn choose(s: &mut Studio, tx: &mut Tx, source: &Source) {
    if tx.key_repeat() || !source.current(s) || super::saving_preset(s) {
        return;
    }
    if super::keybed::eligible(s) {
        crate::typing::cancel(s);
    }
    let Some(e) = s
        .forge
        .editor
        .as_mut()
        .filter(|e| e.preset_save.pending.is_none())
    else {
        return;
    };
    let options = FileDialogOptions {
        title: "Save user preset · new .json name only · Forge patch without rack or effects"
            .into(),
        file_name: Some(suggested_name(e.draft.name())),
        ..Default::default()
    }
    .filter("Forge preset", &["json"]);
    let source = source.clone();
    e.preset_save.pending = Some(Pending {
        source: source.clone(),
        job: None,
    });
    tx.save_file(options, move |s: &mut Studio, answer, tx| {
        if !source.owns(s) {
            return;
        }
        if !source.current(s) {
            cancel(s);
            return;
        }
        let Some(e) = &mut s.forge.editor else { return };
        let Some(request) = e.preset_save.pending.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        match answer {
            Ok(Some(path)) => {
                // The canonical draft contains deletions already applied.
                // Apply's host request can contain null deletion instructions.
                match start(path, &e.draft) {
                    Ok(job) => {
                        request.job = Some(job);
                        tx.wake_after(Duration::from_millis(16));
                        return;
                    }
                    Err(error) => s.notice = format!("Cannot start Forge preset save: {error}"),
                }
            }
            Ok(None) => {}
            Err(error) => s.notice = format!("Cannot open preset save dialog: {error}"),
        }
        cancel(s);
    });
}

pub(super) fn cancel(s: &mut Studio) {
    if let Some(e) = &mut s.forge.editor {
        e.preset_save = State::default();
    }
}

enum Reply {
    Verified(mpsc::Sender<()>),
    Finished(Result<String>),
}

fn report(s: &mut Studio, reply: Result<Reply, mpsc::TryRecvError>) {
    let message = match reply {
        Ok(Reply::Finished(Ok(name))) => {
            format!("Saved {name} · Forge patch only · import the folder in User presets")
        }
        Ok(Reply::Finished(Err(error))) => format!("Cannot save Forge preset: {error:#}"),
        _ => "Preset worker stopped · check the chosen folder before retrying".into(),
    };
    if s.notice.starts_with("Save failed:") {
        s.notice.push_str(" · ");
        s.notice.push_str(&message);
    } else {
        s.notice = message;
    }
}

pub(super) fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    if let Some(job) = &s.forge.publishing {
        match job.0.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(32));
                return false;
            }
            reply => {
                s.forge.publishing = None;
                report(s, reply);
                return true;
            }
        }
    }
    let Some(pending) = s
        .forge
        .editor
        .as_ref()
        .and_then(|e| e.preset_save.pending.as_ref())
    else {
        return false;
    };
    if !pending.source.current(s) {
        cancel(s);
        return true;
    }
    let Some(job) = &pending.job else {
        return false;
    };
    match job.try_recv() {
        Ok(Reply::Verified(grant)) => {
            // The commit point. No filesystem operation runs on the UI thread.
            if let Some(e) = &mut s.forge.editor {
                s.forge.publishing = e
                    .preset_save
                    .pending
                    .take()
                    .and_then(|p| p.job)
                    .map(Publication);
                e.preset_save = State::default();
                let _ = grant.send(());
            }
        }
        Err(mpsc::TryRecvError::Empty) => {}
        reply => {
            report(s, reply);
            cancel(s);
            return true;
        }
    }
    tx.wake_after(Duration::from_millis(32));
    false
}

fn start(path: PathBuf, draft: &Draft) -> Result<mpsc::Receiver<Reply>> {
    let preset = candidate(&path, draft)?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("rune-forge-save-preset".into())
        .spawn(move || {
            let result = save(&path, preset, || {
                let (grant, wait) = mpsc::channel();
                ensure!(tx.send(Reply::Verified(grant)).is_ok(), "Editor closed");
                wait.recv_timeout(Duration::from_secs(60))
                    .context("Save expired or cancelled")
            });
            let _ = tx.send(Reply::Finished(result));
        })?;
    Ok(rx)
}

fn candidate(path: &Path, draft: &Draft) -> Result<Preset> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "Choose a new file ending in .json"
    );
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .context("Use a UTF-8 filename")?;
    ensure!(
        name.trim() == name
            && !name.contains(char::is_control)
            && !name.contains([
                '\u{2028}', '\u{2029}', ':', '\\', '/', '<', '>', '"', '|', '?', '*'
            ])
            && !name.to_ascii_lowercase().ends_with(".rizz"),
        "Use a plain filename without surrounding spaces or a project suffix"
    );
    let mut preset = custom_preset_from_draft(name, draft, &[], &[]).map_err(anyhow::Error::msg)?;
    if preset.patch["set"]
        .as_object()
        .is_some_and(|set| set.is_empty())
    {
        // Check the original before dropping its label. An unresolved sound
        // must never become an anonymous default. For a valid default, a
        // custom label with no controls is illegal; UserBank uses the stem.
        rizz_engine::forge_patch::table_references(&draft.patch().to_string())
            .map_err(anyhow::Error::msg)?;
        preset
            .patch
            .as_object_mut()
            .context("Invalid Forge patch")?
            .remove("preset");
    }
    Ok(preset)
}

fn scan(folder: &Path) -> Result<UserBank> {
    UserBank::scan(folder.to_owned())?
        .recv()
        .context("Preset reader stopped")?
        .map_err(anyhow::Error::msg)
}

fn check_bank(folder: &Path, name: &str) -> Result<()> {
    let existing = scan(folder)?;
    ensure!(
        existing.presets().len() + existing.issues().len() < 256,
        "Choose a folder with fewer than 256 JSON files"
    );
    let folded = name.to_lowercase();
    ensure!(
        !existing
            .presets()
            .iter()
            .any(|p| p.name().to_lowercase() == folded),
        "This folder already has a preset named {name} · choose a unique name"
    );
    // UserBank excludes every member of a duplicate group from presets().
    ensure!(
        !existing
            .issues()
            .iter()
            .any(|issue| issue.contains("duplicate Forge identity")),
        "Resolve duplicate preset names in this bank or choose another folder"
    );
    Ok(())
}

fn save(path: &Path, preset: Preset, authorize: impl FnOnce() -> Result<()>) -> Result<String> {
    let name = preset.name;
    let folder = rizz_persist::paths::canonical_path(path.parent().context("Missing folder")?)?;
    let filename = path.file_name().context("Missing filename")?;
    let destination = folder.join(filename);
    ensure!(
        matches!(destination.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound),
        "File already exists or is inaccessible · choose a new name"
    );

    let raw = serde_json::to_string(&preset.patch)?;
    // Studio slots carry no recipe revisions. Do not attest catalog parity
    // or sample transient host performance lanes from the running instrument.
    let encoded = forge_live::encode_session_state(
        &raw,
        forge_live::patch_parameters(&raw),
        RecipeStateClass::Legacy,
    )?;
    let stage = Staging::new(&folder).context("Creating private preset folder")?;
    let file = stage.path().join(filename);
    {
        let mut out = File::create_new(&file).context("Creating staged preset")?;
        out.write_all(encoded.as_bytes())
            .context("Writing preset")?;
        out.sync_all().context("Syncing preset")?;
    }
    let bank = scan(stage.path())?;
    ensure!(
        matches!(bank.presets(), [p] if p.name() == name && p.patch_json() == raw
            && p.recipe_state() == RecipeStateClass::Legacy),
        "User presets could not verify this patch: {}",
        bank.issues()
            .first()
            .map_or("settings changed on reload", String::as_str)
    );

    // This directory already contains the stage, accounting for the one
    // additional entry after cleanup. Each JSON contributes a preset or issue.
    check_bank(&folder, &name)?;
    authorize()?;
    // A second writer can add a different filename with the same embedded
    // preset identity while Studio waits for authorization.
    check_bank(&folder, &name)?;
    // The bank check and the UI round trip can take time. Refuse an altered
    // stage, including a changed envelope whose host overrides mask an edit.
    ensure!(file.symlink_metadata()?.is_file(), "Preset stage replaced");
    let mut check = Vec::new();
    File::open(&file)?
        .take(encoded.len() as u64 + 1)
        .read_to_end(&mut check)?;
    ensure!(
        check == encoded.as_bytes(),
        "Staged preset changed before publication"
    );
    // Never use rename or fall back to a visible, partially written target.
    fs::hard_link(&file, &destination).context(
        "Cannot publish a new preset · choose an unused name on a volume supporting hard links",
    )?;
    drop(stage);
    #[cfg(unix)]
    if File::open(&folder).and_then(|dir| dir.sync_all()).is_err() {
        return Ok(format!(
            "{} (folder sync unavailable)",
            filename.to_string_lossy()
        ));
    }
    Ok(filename.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime};
    use serde_json::{Value, json};
    use std::{env, time::Instant};

    fn scratch() -> Result<Staging> {
        Ok(Staging::new(Path::new(env!("CARGO_MANIFEST_DIR")))?)
    }

    fn draft(patch: Value) -> Draft {
        Draft::new(
            Target {
                track: rizz_core::TrackId::new(),
                slot: rizz_core::DeviceId::new(),
                revision: 17,
            },
            patch,
        )
        .unwrap()
    }

    #[test]
    fn draft_round_trip_keeps_routes_and_removals_without_claiming_recipe_parity() -> Result<()> {
        let dir = scratch()?;
        let dest = dir.path().join("Réed.JSON");
        let mut d = draft(json!({
            "version":1, "preset":"Ballast",
            "set":{"osc1.pos":0.25,"lfo1.pattern":{"steps":[{"length":"1/2","rate":"1/4"}]}},
            "route":[{"slot":3,"source":"velocity","dest":"osc1.pos","depth":0.2}]
        }));
        d.wobble_rate("1/8").unwrap();
        d.set("osc1.pos", json!(0.625)).unwrap();
        let before = d.patch().clone();
        let edit = d.edit_revision();
        assert_eq!(
            d.request().unwrap().body["set"].get("lfo1.pattern"),
            Some(&Value::Null)
        );
        save(&dest, candidate(&dest, &d)?, || Ok(()))?;
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        let state = forge_live::decode_session_state(&fs::read(&dest)?)?;
        assert_eq!(state.recipe_state, RecipeStateClass::Legacy);
        assert_eq!(
            state.params,
            forge_live::patch_parameters(&state.patch_json)
        );
        assert_eq!(state.params[2], 0.625);
        let bank = scan(dir.path())?;
        assert!(bank.issues().is_empty());
        let [preset] = bank.presets() else {
            anyhow::bail!("Expected one preset")
        };
        assert_eq!(preset.name(), "Réed");
        let mut expected = before.clone();
        expected["preset"] = json!("Réed");
        assert_eq!(
            serde_json::from_str::<Value>(preset.patch_json())?,
            expected
        );
        assert_eq!(d.patch(), &before);
        assert_eq!(d.edit_revision(), edit);
        assert!(d.dirty());
        Ok(())
    }

    #[test]
    fn saved_filter_extremes_reuse_on_fresh_midi_and_reopen() -> Result<()> {
        let dir = scratch()?;
        let dest = dir.path().join("High and Low.json");
        let d = draft(json!({"version":1,"set":{
            "filter1.cutoff":0.94,"filter2.cutoff":0.0,"osc1.pos":0.375
        }}));
        save(&dest, candidate(&dest, &d)?, || Ok(()))?;
        let bank = scan(dir.path())?;
        let sound = bank.presets().first().context("Missing saved patch")?;
        let path = crate::Controller::create(&dir.path().join("Reuse.rizz"))?;
        let mut ctl = crate::Controller::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi(track)?;
        let empty = ctl
            .project()
            .track(track)
            .unwrap()
            .clip(id)
            .unwrap()
            .clone();
        ctl.add_note(&empty, 0, 67, 91)?;
        let before = ctl.project().clone();
        let depth = ctl.undo_stack().undo_len();
        ctl.assign_user_preset(track, sound)?;
        assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
        let installed = ctl.project().track(track).unwrap();
        assert!(Arc::ptr_eq(
            installed.clip(id).unwrap(),
            before.track(track).unwrap().clip(id).unwrap()
        ));
        let controls = ctl.music_rack(track)?.unwrap().macros;
        assert_eq!(&controls[..3], &[0.94, 0.0, 0.375]);
        let slot = installed.native_instrument().unwrap().clone();
        assert_eq!(slot.patch_json, sound.patch_json());
        assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()?);
        let reopened = crate::Controller::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.music_rack(track)?.unwrap().macros, controls);
        assert_eq!(
            reopened.project().track(track).unwrap().native_instrument(),
            Some(&slot)
        );
        Ok(())
    }

    #[test]
    fn captured_extremes_match_preview_on_fresh_midi_and_cold_reopen() -> Result<()> {
        use rizz_engine::forge_node::lanes::RackInputs;

        for (name, number, base) in [
            ("Crosswalk", 1usize, 0.2),
            ("Scoreboard", 1, 0.96),
            ("Long Chute", 7, 0.14),
        ] {
            let dir = scratch()?;
            let dest = dir.path().join(format!("Captured {name}.json"));
            let factory = rizz_dsp::forge::presets::find(name).unwrap();
            let mut d = draft(json!({"version":1,"set":{}}));
            let preset = Preset::from_factory(factory).map_err(anyhow::Error::msg)?;
            d.select(&preset).map_err(anyhow::Error::msg)?;
            // Take the reference before export changes the preset identity.
            let expected = forge_live::patch_parameters(&d.preview().patch().to_string());
            assert_eq!(expected[number - 1], base, "{name} M{number}");
            save(&dest, candidate(&dest, &d)?, || Ok(()))?;
            let bank = scan(dir.path())?;
            assert!(bank.issues().is_empty(), "{name}: {:?}", bank.issues());
            let [sound] = bank.presets() else {
                anyhow::bail!("Expected one captured {name} preset")
            };
            assert_eq!(sound.name(), format!("Captured {name}"));
            assert_eq!(sound.recipe_state(), RecipeStateClass::Legacy);
            let captured = sound.patch_json().to_owned();
            fs::remove_file(&dest)?;

            let path = crate::Controller::create(&dir.path().join("Reuse.rizz"))?;
            let mut ctl = crate::Controller::open(path, true)?;
            let track = ctl.project().tracks()[0].id();
            let id = ctl.append_midi(track)?;
            let owner = ctl.project().track(track).unwrap();
            assert!(owner.native_instrument().is_none());
            let empty = owner.clip(id).unwrap().clone();
            ctl.add_note(&empty, 0, 67, 91)?;
            assert!(ctl.music_rack(track)?.is_none());
            ctl.assign_user_preset(track, sound)?;
            drop(bank);

            let verify = |ctl: &crate::Controller| -> Result<()> {
                let owner = ctl.project().track(track).unwrap();
                let slot = owner.native_instrument().unwrap();
                assert_eq!(slot.patch_json, captured, "{name}");
                let stored = forge_live::patch_parameters(&slot.patch_json);
                assert_eq!(&stored[..7], &expected[..7], "{name}");
                let inputs = RackInputs::read(owner)
                    .map_err(anyhow::Error::msg)?
                    .unwrap();
                let knobs = ctl.music_rack(track)?.unwrap().macros;
                for i in 0..7 {
                    let (desc, start, end) = inputs.single_control(i + 1).unwrap();
                    assert_eq!(desc.key, rizz_dsp::forge::params::DESCRIPTORS[i].key);
                    let actual = start + (end - start) * f64::from(knobs[i]);
                    assert!(
                        (actual - expected[i]).abs() <= f64::from(f32::EPSILON) * 0.5,
                        "{name} M{}: installed {actual}, preview {}",
                        i + 1,
                        expected[i]
                    );
                }
                Ok(())
            };
            verify(&ctl)?;
            let copy = ctl.save_copy()?;
            drop(ctl);
            verify(&crate::Controller::open(copy, true)?)?;
        }
        Ok(())
    }

    #[test]
    fn invalid_names_and_duplicate_bank_labels_leave_files_untouched() -> Result<()> {
        let dir = scratch()?;
        let d = draft(json!({"version":1,"set":{"osc1.pos":0.375}}));
        for name in [
            "ballast.json",
            " extra.json",
            "stream:extra.json",
            "Song.rizz.json",
            "file.wav",
        ] {
            assert!(candidate(&dir.path().join(name), &d).is_err(), "{name}");
        }
        assert!(candidate(&dir.path().join(format!("{}.json", "a".repeat(65))), &d).is_err());
        assert!(candidate(Path::new("relative.json"), &d).is_err());
        let original = dir.path().join("Other.json");
        let bytes = br#"{"version":1,"preset":"Breeze","set":{"osc1.pos":0.1}}"#;
        fs::write(&original, bytes)?;
        for path in [original.clone(), dir.path().join("BREEZE.json")] {
            assert!(
                save(&path, candidate(&path, &d)?, || panic!(
                    "unexpected publication"
                ))
                .is_err()
            );
        }
        assert_eq!(fs::read(original)?, bytes);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn conflicting_identity_during_authorization_leaves_the_other_file_intact() -> Result<()> {
        let dir = scratch()?;
        let dest = dir.path().join("Breeze.json");
        let other = dir.path().join("Other.json");
        let bytes = br#"{"version":1,"preset":"Breeze","set":{"osc1.pos":0.1}}"#;
        let d = draft(json!({"version":1,"set":{"osc1.pos":0.375}}));
        let result = save(&dest, candidate(&dest, &d)?, || {
            File::create_new(&other)?.write_all(bytes)?;
            Ok(())
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("already has a preset")
        );
        assert!(!dest.exists());
        assert_eq!(fs::read(other)?, bytes);
        Ok(())
    }

    #[test]
    fn worker_cancel_and_late_collision_never_publish_partial_output() -> Result<()> {
        let dir = scratch()?;
        let dest = dir.path().join("Quiet.json");
        let d = draft(json!({"version":1,"set":{}}));
        for collide in [false, true] {
            let job = start(dest.clone(), &d)?;
            let receive = || job.recv_timeout(Duration::from_secs(30));
            let Reply::Verified(grant) = receive()? else {
                anyhow::bail!("Verification failed")
            };
            assert!(!dest.exists());
            if collide {
                File::create_new(&dest)?.write_all(b"another writer")?;
                grant.send(())?;
            } else {
                drop(grant);
            }
            assert!(matches!(receive()?, Reply::Finished(Err(_))));
            assert_eq!(fs::read_dir(dir.path())?.count(), usize::from(collide));
        }
        assert_eq!(fs::read(dest)?, b"another writer");
        Ok(())
    }

    #[test]
    fn invalid_patch_fails_user_bank_validation_before_publication() -> Result<()> {
        let dir = scratch()?;
        let path = dir.path().join("Rejected.json");
        let d = draft(json!({"version":1,"set":{"osc1.pos":0.5}}));
        let mut preset = candidate(&path, &d)?;
        preset.patch["set"]["osc1.pos"] = json!(2.0);
        let error = save(&path, preset, || panic!("invalid patch")).unwrap_err();
        assert!(error.to_string().contains("osc1.pos"), "{error:#}");
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn dialog_cancel_stale_reopen_and_save_preserve_the_project() -> Result<()> {
        // Studio opens its browser during construction. Isolate the child
        // before even loading the null-audio fixture. Only poll this module.
        const CHILD: &str = "RIZZ_TEST_FORGE_PRESET_SAVE_ROOT";
        let Some(root) = env::var_os(CHILD) else {
            let dir = scratch()?;
            let root = rizz_persist::paths::canonical_path(dir.path())?;
            let status = std::process::Command::new(env::current_exe()?)
                .current_dir(&root)
                .arg("--exact")
                .arg("forge::preset_save::tests::dialog_cancel_stale_reopen_and_save_preserve_the_project")
                .env("RIZZ_AUDIO", "0")
                .envs([CHILD, "HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "XDG_DATA_HOME",
                    "XDG_CONFIG_HOME", "TMPDIR", "TEMP", "TMP"].map(|k| (k, &root)))
                .status()?;
            ensure!(status.success() && root.join("passed").is_file());
            return Ok(());
        };
        let root = PathBuf::from(root);
        ensure!(env::current_dir()? == root && env::temp_dir() == root);
        ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
        let path = crate::Controller::create(&root.join("Song.rizz"))?;
        let bytes = fs::read(&path)?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        assert!(s.null);
        s.song.ctl.add_live_forge_track("Ballast")?;
        s.song.reindex();
        crate::forge::open_first_playable(&mut s);
        let target = s.forge.editor.as_ref().unwrap().draft.target();
        let doc = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        fn view(s: &Studio, _: &mut Cx<Studio>) -> El {
            crate::forge::view(s, 1280., 800.)
        }
        fn editor(rt: &Runtime<Studio>) -> &Editor {
            rt.state.forge.editor.as_ref().unwrap()
        }
        let mut rt = Runtime::new(s, view, (1280., 800.), Env::new(true, 1.));
        let dest = root.join("Amber Reed.json");
        rt.frame(0.);
        rt.click(KEY);
        let (_, options) = rt.file_dialog().expect("Save user preset dialog");
        assert!(options.file_name.as_deref().unwrap().ends_with(".json"));
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        rt.click(KEY);
        rt.update(|s, _| {
            crate::forge::editor::cancel(s, target);
            crate::forge::editor::open(s, target, None);
            s.notice = "Reopened".into();
        });
        rt.resolve_file_dialog(Some(dest.clone())).unwrap();
        rt.frame(0.016);
        assert_eq!(rt.state.notice, "Reopened");
        assert!(editor(&rt).preset_save.pending.is_none());
        rt.frame(0.016);
        rt.settle_all();
        rt.click(KEY);
        let opened_at = editor(&rt).draft.edit_revision();
        rt.update(|s, _| crate::forge::edit(s, target, |d| d.set("osc1.pos", json!(0.8125))));
        assert_ne!(opened_at, editor(&rt).draft.edit_revision());
        rt.resolve_file_dialog(Some(dest.clone())).unwrap();
        rt.frame(0.016);
        assert!(editor(&rt).preset_save.pending.is_none());
        assert!(!dest.exists());
        rt.frame(0.016);
        let patch = editor(&rt).draft.patch().clone();
        rt.click(KEY);
        rt.resolve_file_dialog(Some(dest.clone())).unwrap();
        rt.frame(0.016);
        let deadline = Instant::now() + Duration::from_secs(30);
        while crate::forge::saving_preset(&rt.state) {
            ensure!(Instant::now() < deadline, "Save timed out");
            rt.update(|s, tx| {
                poll(s, tx);
            });
            std::thread::yield_now();
        }
        assert!(dest.is_file(), "{}", rt.state.notice);
        let saved = forge_live::decode_session_state(&fs::read(&dest)?)?;
        assert_eq!(saved.params[2], 0.8125);
        let d = &editor(&rt).draft;
        assert_eq!(d.patch(), &patch);
        assert!(d.dirty() && Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert_eq!(rt.state.song.ctl.document_revision(), target.revision);
        let (send, recv) = mpsc::channel();
        rt.state.forge.publishing = Some(Publication(recv));
        rt.update(|s, _| crate::forge::editor::cancel(s, target));
        assert!(rt.state.forge.editor.is_none() && crate::forge::pending(&rt.state));
        rt.state.notice = "Save failed: project write refused · use Save As".into();
        send.send(Reply::Finished(Ok("Amber Reed.json".into())))
            .unwrap();
        rt.update(|s, tx| assert!(poll(s, tx)));
        assert!(!crate::forge::saving_preset(&rt.state));
        assert!(
            rt.state
                .notice
                .starts_with("Save failed: project write refused")
        );
        assert!(rt.state.notice.contains("Saved Amber Reed.json"));
        assert_eq!(fs::read(path)?, bytes);
        File::create_new(root.join("passed"))?;
        Ok(())
    }
}
