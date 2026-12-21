//! Offline audible-change probe for the Forge editor slice.
//!
//! ```text
//! cargo run --locked -p rizz-vm --features engine --example forge_audition -- target/forge-audition
//! ```
//!
//! The probe opens a real `NativeInstrumentSlot`, edits it through the shared
//! draft/session contract, validates each Apply request, and renders exact
//! before/after patch pairs through canonical `forge_patch` + `ForgeNode`. It
//! writes stereo WAVs; it does not implement synthesis or patch merging itself.

#[cfg(feature = "engine")]
mod audition {
    use rizz_core::{
        ConstantTempoMap, DeviceId, NativeInstrumentSlot, Rgb, TempoBpm, Track, TrackId,
    };
    use rizz_dsp::forge::presets;
    use rizz_engine::{
        forge_node::{CompiledNote, ForgeNode},
        forge_patch::RecipeBanks,
    };
    use rizz_vm::forge::editor::SlotEditor;
    use serde_json::{Value, json};
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    const RATE: u32 = 48_000;
    const FRAMES: usize = 48_000;

    pub fn run() -> Result<(), String> {
        let out = std::env::args()
            .nth(1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target/forge-audition"));
        fs::create_dir_all(&out).map_err(|e| format!("Create {}: {e}", out.display()))?;

        let factory = presets::find("Deep Diction").ok_or("Missing Deep Diction preset")?;
        let track = Track::new(TrackId::new(), "Forge audition", Rgb::new(30, 180, 200))
            .with_native_instrument(Some(NativeInstrumentSlot {
                id: DeviceId::new(),
                enabled: true,
                patch_json: factory.patch_json(),
            }));
        let before_json = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let before_patch: Value =
            serde_json::from_str(&before_json).map_err(|e| format!("Decode factory patch: {e}"))?;
        let moving: Vec<String> = before_patch["route"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|route| route["dest"] == "osc1.pos")
            .map(|route| {
                format!(
                    "{} depth {}",
                    route["source"].as_str().unwrap_or("unknown"),
                    route["depth"].as_f64().unwrap_or_default()
                )
            })
            .collect();
        if moving.is_empty() {
            return Err("Deep Diction no longer modulates osc1.pos".into());
        }

        let before = render(&before_json)?;
        validate_stereo("before", &before.0, &before.1)?;
        let before_path = out.join("forge-before.wav");
        write_wav(&before_path, &before.0, &before.1)?;
        let before_stats = stats(&before.0, &before.1);
        println!("before={} {}", before_path.display(), before_stats);
        println!("osc1.pos_destinations={}", moving.join(", "));

        #[derive(Clone, Copy)]
        enum EditKind {
            Scalar,
            EnvelopeDrag,
            FilterDrag,
            RatePattern,
            Performance,
            MacroPerformance,
            MatrixTopology,
            VoiceBassToLead,
            Preset,
        }

        struct Scenario {
            name: &'static str,
            key: &'static str,
            input: &'static str,
            kind: EditKind,
            expected_keys: &'static [&'static str],
            route_change: bool,
        }

        for scenario in [
            Scenario {
                name: "oscillator",
                key: "osc1.pos",
                input: "0,62",
                kind: EditKind::Scalar,
                expected_keys: &["osc1.pos"],
                route_change: false,
            },
            Scenario {
                name: "oscillator-table",
                key: "osc1.table",
                input: "Basic",
                kind: EditKind::Scalar,
                expected_keys: &["osc1.table"],
                route_change: false,
            },
            Scenario {
                name: "filter",
                key: "filter1.cutoff",
                input: "1.25 kHz",
                kind: EditKind::Scalar,
                expected_keys: &["filter1.cutoff"],
                route_change: false,
            },
            Scenario {
                name: "filter-drag",
                key: "filter1.cutoff",
                input: "drag cutoff +0.22 normalized, resonance +0.55",
                kind: EditKind::FilterDrag,
                expected_keys: &["filter1.cutoff", "filter1.resonance"],
                route_change: false,
            },
            Scenario {
                name: "modulation-depth",
                key: "matrix.2.depth",
                input: "0.5",
                kind: EditKind::Scalar,
                expected_keys: &["matrix.2.depth"],
                route_change: false,
            },
            Scenario {
                name: "envelope",
                key: "env1.attack",
                input: "500 ms",
                kind: EditKind::Scalar,
                expected_keys: &["env1.attack"],
                route_change: false,
            },
            Scenario {
                name: "envelope-drag",
                key: "env1.decay",
                input: "drag decay -0.19 s, sustain -0.70",
                kind: EditKind::EnvelopeDrag,
                expected_keys: &["env1.decay", "env1.sustain"],
                route_change: false,
            },
            Scenario {
                name: "lfo",
                key: "lfo1.sync",
                input: "1/8",
                kind: EditKind::Scalar,
                expected_keys: &["lfo1.sync"],
                route_change: false,
            },
            Scenario {
                name: "lfo-rate-pattern",
                key: "lfo1.pattern",
                input: "starter at 1/16 step lengths",
                kind: EditKind::RatePattern,
                expected_keys: &["lfo1.pattern"],
                route_change: false,
            },
            Scenario {
                name: "performance-grit",
                key: "filter1.drive",
                input: "Grit 9 dB",
                kind: EditKind::Performance,
                expected_keys: &["filter1.drive"],
                route_change: false,
            },
            Scenario {
                name: "macro-performance",
                key: "macro1",
                input: "route slot 1 to macro1, then perform macro1 0.85",
                kind: EditKind::MacroPerformance,
                expected_keys: &["macro1"],
                route_change: true,
            },
            Scenario {
                name: "voice-bass-to-lead",
                key: "glide.time",
                input: "mono legato constant-rate 180 ms glide, 4 kHz lead cutoff",
                kind: EditKind::VoiceBassToLead,
                expected_keys: &[
                    "filter1.cutoff",
                    "glide.time",
                    "glide.trigger",
                    "glide.type",
                    "mode",
                    "polyphony",
                ],
                route_change: false,
            },
            Scenario {
                name: "matrix-topology",
                key: "route",
                input: "set slot 1 source exactly to env1",
                kind: EditKind::MatrixTopology,
                expected_keys: &[],
                route_change: true,
            },
            Scenario {
                name: "preset-selection",
                key: "preset",
                input: "Cloud Map",
                kind: EditKind::Preset,
                expected_keys: &[],
                route_change: true,
            },
        ] {
            let Scenario {
                name,
                key,
                input,
                kind,
                expected_keys,
                route_change,
            } = scenario;
            let mut session = SlotEditor::open(&track, 1)?;
            match kind {
                EditKind::Scalar => apply_type(&mut session, key, input)?,
                EditKind::EnvelopeDrag => apply_envelope_drag(&mut session)?,
                EditKind::FilterDrag => apply_filter_drag(&mut session)?,
                EditKind::RatePattern => apply_rate_pattern(&mut session)?,
                EditKind::Performance => apply_performance_grit(&mut session)?,
                EditKind::MacroPerformance => apply_macro_performance(&mut session)?,
                EditKind::MatrixTopology => apply_matrix_topology(&mut session)?,
                EditKind::VoiceBassToLead => apply_voice_bass_to_lead(&mut session)?,
                EditKind::Preset => apply_preset(&mut session)?,
            }
            let request = session
                .apply_request(&track, 1)?
                .ok_or(format!("Expected an audible Forge {name} edit"))?;

            let mut slot = track
                .native_instrument()
                .ok_or("Missing native instrument")?
                .clone();
            let preview = session.draft().preview();
            if preview.target() != request.target {
                return Err(format!("Preview target diverged for {name}"));
            }
            let preview_bytes = preview
                .to_bounded_json()
                .map_err(|e| format!("Encode bounded {name} preview: {e}"))?;
            let preview_len = preview_bytes.len();
            slot.patch_json = String::from_utf8(preview_bytes)
                .map_err(|e| format!("Decode bounded {name} preview bytes: {e}"))?;
            let after_json = slot.patch_json.clone();
            let after_patch: Value = serde_json::from_str(&after_json)
                .map_err(|e| format!("Decode edited patch: {e}"))?;
            let before_set = before_patch["set"]
                .as_object()
                .ok_or("Missing factory set")?;
            let after_set = after_patch["set"].as_object().ok_or("Missing edited set")?;
            let mut changed: Vec<_> = before_set
                .keys()
                .chain(after_set.keys())
                .filter(|key| before_set.get(*key) != after_set.get(*key))
                .collect();
            changed.sort();
            changed.dedup();
            let changed_keys: Vec<_> = changed.iter().map(|key| key.as_str()).collect();
            if matches!(kind, EditKind::Preset) {
                if !request.replace || request.body["preset"] != "Cloud Map" {
                    return Err(
                        "Preset selection did not produce a replacement Apply request".into(),
                    );
                }
            } else if changed_keys != expected_keys
                || (before_patch["route"] != after_patch["route"]) != route_change
            {
                return Err(format!(
                    "{name} audition does not have the expected isolated patch shape: {changed:?}"
                ));
            }
            let request_value = &request.body["set"][key];
            let rendered_value = &after_patch["set"][key];
            // Continuous controls cross a JSON serialize/parse boundary here;
            // accept only a negligible last-bit wire difference, never a unit conversion mismatch.
            let same_wire = request_value == rendered_value
                || request_value
                    .as_f64()
                    .zip(rendered_value.as_f64())
                    .is_some_and(|(a, b)| (a - b).abs() <= 1e-12);
            if !expected_keys.is_empty() && !same_wire {
                return Err(format!(
                    "Apply request does not carry the rendered {key} edit: request={request_value} after={rendered_value}"
                ));
            }
            if matches!(kind, EditKind::MatrixTopology)
                && !after_patch["route"].as_array().is_some_and(|routes| {
                    routes
                        .iter()
                        .any(|route| route["slot"] == 1 && route["source"] == "env1")
                })
            {
                return Err("Matrix topology edit did not move slot 1 to env1".into());
            }
            if matches!(kind, EditKind::Performance) && request.grit != Some(0.5) {
                return Err("Apply request does not carry the explicit Grit insert intent".into());
            }

            let audio_before_owned;
            let audio_before = if matches!(kind, EditKind::MacroPerformance) {
                audio_before_owned = render(&macro_opening_json(&before_patch)?)?;
                &audio_before_owned
            } else {
                &before
            };
            let after = render(&after_json)?;
            validate_stereo(name, &after.0, &after.1)?;
            let after_path = out.join(format!("forge-{name}-after.wav"));
            write_wav(&after_path, &after.0, &after.1)?;
            let after_stats = stats(&after.0, &after.1);
            let difference = mean_abs_difference(&audio_before.0, &after.0);
            println!(
                "scenario={name} key={key} input={input:?} target={:?}",
                request.target
            );
            println!(
                "{name}.preview_revision={} {name}.preview_bytes={preview_len}",
                preview.edit_revision()
            );
            println!("after={} {}", after_path.display(), after_stats);
            println!("{name}.mean_abs_left_difference={difference:.6}");
            if difference < 0.001 {
                return Err(format!("Rendered {name} patches are not audibly distinct"));
            }
            match kind {
                EditKind::Scalar => {
                    rollback_exact(&track, key, input)?;
                    println!("{name}.transaction_rollback=exact");
                }
                EditKind::EnvelopeDrag => {
                    rollback_exact_envelope_drag(&track)?;
                    println!("{name}.transaction_rollback=exact");
                }
                EditKind::FilterDrag => {
                    rollback_exact_filter_drag(&track)?;
                    println!("{name}.transaction_rollback=exact");
                }
                EditKind::RatePattern => {
                    rollback_exact_rate_pattern(&track)?;
                    println!("{name}.draft_rollback=exact");
                }
                EditKind::Performance => {
                    rollback_exact_performance_grit(&track)?;
                    println!("{name}.draft_rollback=exact");
                }
                EditKind::MacroPerformance => {
                    rollback_exact_macro_performance(&track)?;
                    println!("{name}.draft_rollback=exact");
                }
                EditKind::MatrixTopology => {
                    rollback_exact_matrix_topology(&track)?;
                    println!("{name}.draft_rollback=exact");
                }
                EditKind::VoiceBassToLead => {
                    rollback_exact_voice_bass_to_lead(&track)?;
                    println!("{name}.draft_rollback=exact");
                }
                EditKind::Preset => {
                    rollback_exact_preset(&track)?;
                    println!("{name}.draft_rollback=exact");
                }
            }
        }

        use rizz_vm::forge::touch::{AuditionIntent, AuditionTouch};
        let mut audition = AuditionTouch::default();
        audition.select_key(60)?;
        let compare = audition.compare();
        let AuditionIntent::CompareVelocities {
            key,
            soft_velocity,
            hard_velocity,
        } = compare
        else {
            return Err("Audition compare did not produce a bounded velocity comparison".into());
        };
        let notes = [
            CompiledNote {
                start: 0,
                off: 18_000,
                note_tick: 0,
                lane: 0,
                key,
                velocity: soft_velocity,
            },
            CompiledNote {
                start: 24_000,
                off: 42_000,
                note_tick: 0,
                lane: 1,
                key,
                velocity: hard_velocity,
            },
        ];
        let comparison = render_notes(&before_json, &notes)?;
        validate_stereo("audition-compare", &comparison.0, &comparison.1)?;
        let compare_path = out.join("forge-audition-soft-hard-compare.wav");
        write_wav(&compare_path, &comparison.0, &comparison.1)?;
        let soft_rms = rms(&comparison.0[1_000..17_000]);
        let hard_rms = rms(&comparison.0[25_000..41_000]);
        println!(
            "audition_compare={} key={key} soft_velocity={soft_velocity} hard_velocity={hard_velocity}",
            compare_path.display()
        );
        println!("audition_compare.soft_rms={soft_rms:.6}");
        println!("audition_compare.hard_rms={hard_rms:.6}");
        if key != 60 || soft_velocity >= hard_velocity || hard_rms <= soft_rms {
            return Err(format!(
                "Soft/hard audition comparison is not an identical-pitch increasing-intensity render: soft={soft_rms:.6} hard={hard_rms:.6}"
            ));
        }
        Ok(())
    }

    fn rms(samples: &[f32]) -> f64 {
        (samples.iter().map(|x| f64::from(x * x)).sum::<f64>() / samples.len() as f64).sqrt()
    }

    fn apply_type(session: &mut SlotEditor, key: &'static str, input: &str) -> Result<(), String> {
        use rizz_vm::forge::control::{Gesture, ScalarTransaction};
        let mut transaction = ScalarTransaction::begin(session.draft(), key)
            .ok_or(format!("Missing scalar control {key}"))?;
        transaction
            .change(session.draft_mut(), Gesture::Type(input.into()))
            .map_err(|e| format!("Type {input:?} into {key}: {e}"))?;
        transaction
            .commit(session.draft_mut())
            .map_err(|e| format!("Commit {key}: {e}"))?;
        Ok(())
    }

    fn rollback_exact(track: &Track, key: &'static str, input: &str) -> Result<(), String> {
        use rizz_vm::forge::control::{Gesture, ScalarTransaction};
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        let mut transaction = ScalarTransaction::begin(session.draft(), key)
            .ok_or(format!("Missing scalar control {key}"))?;
        transaction
            .change(session.draft_mut(), Gesture::Type(input.into()))
            .map_err(|e| format!("Rollback probe type {input:?} into {key}: {e}"))?;
        transaction
            .cancel(session.draft_mut())
            .map_err(|e| format!("Cancel {key}: {e}"))?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err(format!("Cancel did not restore the opening {key} patch"));
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err(format!("Cancel left a spurious {key} Apply request"));
        }
        Ok(())
    }

    fn apply_envelope_drag(session: &mut SlotEditor) -> Result<(), String> {
        use rizz_vm::forge::control::ScalarGestureEnd;
        use rizz_vm::forge::envelope::{EnvelopeDrag, EnvelopeHandle};
        let mut drag = EnvelopeDrag::begin(session.draft(), EnvelopeHandle::DecayEnd, 1)
            .ok_or("Missing envelope decay/sustain drag")?;
        drag.change(session.draft_mut(), -0.19, -0.70)
            .map_err(|e| format!("Drag envelope decay/sustain: {e}"))?;
        let end = drag
            .commit(session.draft_mut())
            .map_err(|e| format!("Commit envelope drag: {e}"))?;
        if end != (ScalarGestureEnd::Commit { changed: true }) {
            return Err("Envelope drag did not commit a canonical change".into());
        }
        Ok(())
    }

    fn rollback_exact_envelope_drag(track: &Track) -> Result<(), String> {
        use rizz_vm::forge::envelope::{EnvelopeDrag, EnvelopeHandle};
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        let mut drag = EnvelopeDrag::begin(session.draft(), EnvelopeHandle::DecayEnd, 1)
            .ok_or("Missing envelope decay/sustain rollback drag")?;
        drag.change(session.draft_mut(), -0.19, -0.70)
            .map_err(|e| format!("Rollback probe envelope drag: {e}"))?;
        drag.cancel(session.draft_mut())
            .map_err(|e| format!("Cancel envelope drag: {e}"))?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode envelope-drag rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening envelope-drag patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious envelope-drag Apply request".into());
        }
        Ok(())
    }

    fn apply_filter_drag(session: &mut SlotEditor) -> Result<(), String> {
        use rizz_vm::forge::control::ScalarGestureEnd;
        use rizz_vm::forge::filter::FilterDrag;
        let mut drag = FilterDrag::begin(session.draft(), 1).ok_or("Missing filter drag")?;
        drag.change(session.draft_mut(), 0.22, 0.55)
            .map_err(|e| format!("Drag filter cutoff/resonance: {e}"))?;
        let end = drag
            .commit(session.draft_mut())
            .map_err(|e| format!("Commit filter drag: {e}"))?;
        if end != (ScalarGestureEnd::Commit { changed: true }) {
            return Err("Filter drag did not commit a canonical change".into());
        }
        Ok(())
    }

    fn rollback_exact_filter_drag(track: &Track) -> Result<(), String> {
        use rizz_vm::forge::filter::FilterDrag;
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        let mut drag =
            FilterDrag::begin(session.draft(), 1).ok_or("Missing filter rollback drag")?;
        drag.change(session.draft_mut(), 0.22, 0.55)
            .map_err(|e| format!("Rollback probe filter drag: {e}"))?;
        drag.cancel(session.draft_mut())
            .map_err(|e| format!("Cancel filter drag: {e}"))?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode filter-drag rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening filter-drag patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious filter-drag Apply request".into());
        }
        Ok(())
    }

    fn apply_rate_pattern(session: &mut SlotEditor) -> Result<(), String> {
        use rizz_vm::forge::modulation::RatePatternEdit;
        let mut pattern = RatePatternEdit::starter();
        for step in 0..pattern.len() {
            pattern
                .set_step_length(step, "1/16")
                .map_err(|e| format!("Set rate-pattern step length: {e}"))?;
        }
        session
            .draft_mut()
            .pattern("lfo1.pattern", Some(pattern.into_value()))
            .map_err(|e| format!("Apply rate pattern: {e}"))
    }

    fn rollback_exact_rate_pattern(track: &Track) -> Result<(), String> {
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        apply_rate_pattern(&mut session)?;
        session.cancel()?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode rate-pattern rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening rate-pattern patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious rate-pattern Apply request".into());
        }
        Ok(())
    }

    fn apply_performance_grit(session: &mut SlotEditor) -> Result<(), String> {
        let factory = presets::find("Deep Diction").ok_or("Missing Deep Diction preset")?;
        let preset = rizz_vm::forge::Preset::from_factory(factory)?;
        let mapping = preset
            .mappings
            .iter()
            .find(|mapping| mapping.label == "Grit" && mapping.key == "filter1.drive")
            .ok_or("Deep Diction lost its canonical Grit mapping")?;
        session
            .draft_mut()
            .performance(mapping, 9.)
            .map_err(|e| format!("Apply Grit performance edit: {e}"))
    }

    fn rollback_exact_performance_grit(track: &Track) -> Result<(), String> {
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        apply_performance_grit(&mut session)?;
        session.cancel()?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode performance rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening performance patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious performance Apply request".into());
        }
        Ok(())
    }

    fn apply_macro_performance(session: &mut SlotEditor) -> Result<(), String> {
        use rizz_vm::forge::modulation::RouteField;
        session
            .draft_mut()
            .set_route_field(1, RouteField::Source, Some("macro1"))
            .map_err(|e| format!("Route matrix slot 1 to macro1: {e}"))?;
        apply_type(session, "macro1", "0.85")
    }

    fn macro_opening_json(before_patch: &Value) -> Result<String, String> {
        let mut opening = before_patch.clone();
        opening["set"]["macro1"] = json!(0.);
        let route = opening["route"]
            .as_array_mut()
            .and_then(|routes| routes.iter_mut().find(|route| route["slot"] == 1))
            .and_then(Value::as_object_mut)
            .ok_or("Deep Diction lost matrix slot 1")?;
        route.insert("source".into(), json!("macro1"));
        route.remove("via");
        serde_json::to_string(&opening).map_err(|e| format!("Encode macro opening patch: {e}"))
    }

    fn rollback_exact_macro_performance(track: &Track) -> Result<(), String> {
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        apply_macro_performance(&mut session)?;
        session.cancel()?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode macro rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening macro patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious macro Apply request".into());
        }
        Ok(())
    }

    fn apply_voice_bass_to_lead(session: &mut SlotEditor) -> Result<(), String> {
        apply_type(session, "glide.time", "180 ms")?;
        apply_type(session, "filter1.cutoff", "4 kHz")?;
        session
            .draft_mut()
            .set("mode", Value::String("mono".into()))
            .map_err(|e| format!("Set voice mode: {e}"))?;
        session
            .draft_mut()
            .set("polyphony", Value::from(1_u64))
            .map_err(|e| format!("Set voice limit: {e}"))?;
        session
            .draft_mut()
            .set("glide.trigger", Value::String("legato".into()))
            .map_err(|e| format!("Set glide trigger: {e}"))?;
        session
            .draft_mut()
            .set("glide.type", Value::String("rate".into()))
            .map_err(|e| format!("Set glide type: {e}"))
    }

    fn rollback_exact_voice_bass_to_lead(track: &Track) -> Result<(), String> {
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        apply_voice_bass_to_lead(&mut session)?;
        session.cancel()?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode voice rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening voice patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious voice Apply request".into());
        }
        Ok(())
    }

    fn apply_matrix_topology(session: &mut SlotEditor) -> Result<(), String> {
        use rizz_vm::forge::modulation::RouteField;
        session
            .draft_mut()
            .set_route_field(1, RouteField::Source, Some("env1"))
            .map_err(|e| format!("Set matrix source: {e}"))
    }

    fn rollback_exact_matrix_topology(track: &Track) -> Result<(), String> {
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        apply_matrix_topology(&mut session)?;
        session.cancel()?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode matrix rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening matrix patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious matrix Apply request".into());
        }
        Ok(())
    }

    fn apply_preset(session: &mut SlotEditor) -> Result<(), String> {
        let factory = presets::find("Cloud Map").ok_or("Missing Cloud Map preset")?;
        let preset = rizz_vm::forge::Preset::from_factory(factory)?;
        session
            .draft_mut()
            .select(&preset)
            .map_err(|e| format!("Select Cloud Map preset: {e}"))
    }

    fn rollback_exact_preset(track: &Track) -> Result<(), String> {
        let original = track
            .native_instrument()
            .ok_or("Missing native instrument")?
            .patch_json
            .clone();
        let mut session = SlotEditor::open(track, 1)?;
        apply_preset(&mut session)?;
        session.cancel()?;
        let original: Value = serde_json::from_str(&original)
            .map_err(|e| format!("Decode preset rollback opening patch: {e}"))?;
        if session.draft().patch() != &original {
            return Err("Cancel did not restore the opening preset patch".into());
        }
        if session.apply_request(track, 1)?.is_some() {
            return Err("Cancel left a spurious preset Apply request".into());
        }
        Ok(())
    }

    fn render(patch_json: &str) -> Result<(Vec<f32>, Vec<f32>), String> {
        let note = CompiledNote {
            start: 0,
            off: 36_000,
            note_tick: 0,
            lane: 0,
            key: 45,
            velocity: 100,
        };
        render_notes(patch_json, &[note])
    }

    fn render_notes(
        patch_json: &str,
        notes: &[CompiledNote],
    ) -> Result<(Vec<f32>, Vec<f32>), String> {
        let mut banks = RecipeBanks::default();
        let patch = banks.bind(patch_json)?;
        let map = ConstantTempoMap::new(TempoBpm::new(120.).unwrap(), RATE)
            .map_err(|e| format!("Tempo map: {e}"))?;
        let mut node = ForgeNode::prepare(map, patch, notes)
            .map_err(|e| format!("Prepare ForgeNode: {e:?}"))?;
        let positions: Vec<_> = (0..FRAMES as i64).collect();
        let mut left = vec![0.; FRAMES];
        let mut right = vec![0.; FRAMES];
        node.render(&positions, &mut left, &mut right);
        Ok((left, right))
    }

    fn validate_stereo(name: &str, left: &[f32], right: &[f32]) -> Result<(), String> {
        if left.len() != right.len() || left.is_empty() {
            return Err(format!("{name}: invalid stereo frame count"));
        }
        if !left.iter().chain(right).all(|x| x.is_finite()) {
            return Err(format!("{name}: non-finite sample"));
        }
        for (channel, samples) in [("left", left), ("right", right)] {
            let rms = (samples.iter().map(|x| f64::from(x * x)).sum::<f64>()
                / samples.len() as f64)
                .sqrt();
            if rms < 0.0001 {
                return Err(format!("{name}: silent {channel} channel"));
            }
        }
        Ok(())
    }

    struct Stats {
        peak: f32,
        rms: f32,
        high_ratio: f32,
    }

    impl std::fmt::Display for Stats {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(
                f,
                "peak={:.3} rms={:.3} high_ratio={:.3}",
                self.peak, self.rms, self.high_ratio
            )
        }
    }

    fn stats(left: &[f32], right: &[f32]) -> Stats {
        let mut peak = 0f32;
        let mut energy = 0f64;
        let mut direct = 0f64;
        let mut difference = 0f64;
        for channel in [left, right] {
            let mut previous = 0f32;
            for &sample in channel {
                peak = peak.max(sample.abs());
                energy += f64::from(sample * sample);
                direct += f64::from(sample * sample);
                let delta = sample - previous;
                difference += f64::from(delta * delta);
                previous = sample;
            }
        }
        let count = (left.len() + right.len()) as f64;
        Stats {
            peak,
            rms: (energy / count).sqrt() as f32,
            high_ratio: (difference / direct.max(1e-12)).sqrt() as f32,
        }
    }

    fn mean_abs_difference(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len().max(1) as f32
    }

    fn write_wav(path: &Path, left: &[f32], right: &[f32]) -> Result<(), String> {
        let frames = left.len().min(right.len());
        let data_len = (frames * 2 * 2) as u32;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&RATE.to_le_bytes());
        bytes.extend_from_slice(&(RATE * 2 * 2).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for (&l, &r) in left.iter().zip(right).take(frames) {
            for sample in [l, r] {
                let pcm = (sample.clamp(-1., 1.) * 32767.).round() as i16;
                bytes.extend_from_slice(&pcm.to_le_bytes());
            }
        }
        fs::write(path, bytes).map_err(|e| format!("Write {}: {e}", path.display()))
    }
}

fn main() {
    #[cfg(feature = "engine")]
    if let Err(error) = audition::run() {
        eprintln!("forge_audition: {error}");
        std::process::exit(1);
    }
    #[cfg(not(feature = "engine"))]
    eprintln!("forge_audition: rerun with `--features engine`");
}
