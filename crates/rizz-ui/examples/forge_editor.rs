//! Independent Forge editor harness.
//!
//! ```text
//! cargo run --locked -p rizz-ui --example forge_editor
//! ```
//!
//! The harness opens an enabled `NativeInstrumentSlot` through `SlotEditor`.
//! Apply validates the exact track/slot/revision before replacing this local
//! example slot; Cancel is lossless. Project ownership, undo and host
//! automation gestures intentionally remain consumer responsibilities.

use eframe::egui;
use rizz_core::{DeviceId, NativeInstrumentSlot, Rgb, Track, TrackId};
use rizz_dsp::forge::{presets, recipes};
use rizz_ui::{
    theme,
    views::forge::Editor,
    vm::forge::{
        Action, Inputs, Mapping, Preset,
        analysis::Frames,
        browser::{PresetNameConflict, custom_preset_name_conflict},
        editor::SlotEditor,
        embedding,
        keybed::keybed_intent_summary,
        lfo::{LfoRateContext, LfoTransportState},
        peak::OutputLevelMeasurement,
        touch::audition_intent_summary,
    },
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputFixture {
    Unavailable,
    Within,
    TruePeakOver,
    OverPulse,
    FullScale,
}

struct App {
    editor: Editor,
    session: SlotEditor,
    track: Track,
    revision: u64,
    presets: Vec<Preset>,
    mappings: Vec<Mapping>,
    mapping_preset: String,
    frames: Option<Frames>,
    frame_position: Option<f32>,
    waveform: Vec<f32>,
    output_fixture: OutputFixture,
    output_pulse_frames: u8,
    lfo_bpm: f64,
    lfo_transport_playing: bool,
    notice: String,
}

fn mappings_for<'a>(presets: &'a [Preset], name: &str) -> &'a [Mapping] {
    presets
        .iter()
        .find(|p| p.name == name)
        .map_or(&[], |p| p.mappings.as_slice())
}

impl App {
    fn new() -> Result<Self, String> {
        let presets = presets::ALL
            .iter()
            .map(Preset::from_factory)
            .collect::<Result<Vec<_>, _>>()?;
        let initial_factory = presets::ALL
            .iter()
            .find(|p| p.name == "Wobble 1/8T")
            .or_else(|| presets::ALL.first())
            .ok_or("No factory Forge presets")?;
        let initial = presets
            .iter()
            .find(|p| p.name == initial_factory.name)
            .ok_or("Factory Forge preset failed to convert")?;
        let initial_mappings = initial.mappings.clone();
        let initial_name = initial.name.clone();
        let track = Track::new(
            TrackId::new(),
            "Forge vertical slice",
            Rgb::new(30, 180, 200),
        )
        .with_native_instrument(Some(NativeInstrumentSlot {
            id: DeviceId::new(),
            enabled: true,
            patch_json: initial_factory.patch_json(),
        }));
        let revision = 1;
        let session = SlotEditor::open(&track, revision)?;
        Ok(Self {
            editor: Editor::default()
                .with_custom_preset_capture(true)
                .with_keybed(true)
                .with_audition_touch(true),
            mappings: initial_mappings,
            session,
            track,
            revision,
            presets,
            mapping_preset: initial_name,
            frames: None,
            frame_position: None,
            waveform: Vec::new(),
            output_fixture: OutputFixture::Within,
            output_pulse_frames: 0,
            lfo_bpm: 120.,
            lfo_transport_playing: false,
            notice: "Native slot harness · Apply updates local instrument state".into(),
        })
    }

    fn sync_mappings(&mut self) {
        let name = self.session.draft().name();
        if name != self.mapping_preset {
            self.mappings = mappings_for(&self.presets, name).to_vec();
            self.mapping_preset = name.to_owned();
        }
    }

    fn install_applied_draft(&mut self) -> Result<String, String> {
        let Some(request) = self.session.apply_request(&self.track, self.revision)? else {
            return Ok("Forge patch already current".into());
        };
        // Harness-only installation: the draft already contains the complete
        // validated v1 patch. Production consumers must instead hand
        // `request.body` and `request.replace` to their canonical patch
        // staging/rendering path so undo and media verification stay atomic.
        let patch_json = serde_json::to_string(self.session.draft().patch())
            .map_err(|e| format!("Encode Forge patch: {e}"))?;
        if patch_json.len() > NativeInstrumentSlot::MAX_PATCH_BYTES {
            return Err("Forge patch exceeds 128 KiB".into());
        }
        let mut slot = self
            .track
            .native_instrument()
            .ok_or("Forge instrument is missing")?
            .clone();
        slot.patch_json = patch_json;
        self.track = self.track.clone().with_native_instrument(Some(slot));
        self.revision += 1;
        self.session = SlotEditor::open(&self.track, self.revision)?;
        Ok(format!(
            "Applied {} at revision {} · replace={}",
            request.last_touched.unwrap_or("preset"),
            self.revision,
            request.replace
        ))
    }

    fn save_custom_preset(&mut self, preset: Preset) -> String {
        match custom_preset_name_conflict(&preset.name, &self.presets) {
            None => {
                let name = preset.name.clone();
                self.presets.push(preset);
                format!("Saved custom preset {name} · document publication unchanged")
            }
            Some(PresetNameConflict::Factory) => {
                format!(
                    "Save rejected: {preset_name} conflicts with the factory library",
                    preset_name = preset.name
                )
            }
            Some(PresetNameConflict::Library { .. }) => {
                format!("Save rejected: {} already exists", preset.name)
            }
        }
    }

    fn next_output_measurement(&mut self) -> Option<OutputLevelMeasurement> {
        let pulse_active = self.output_pulse_frames > 0;
        if pulse_active {
            self.output_pulse_frames -= 1;
        }
        match self.output_fixture {
            OutputFixture::Unavailable => None,
            OutputFixture::Within => OutputLevelMeasurement::new(0.5, 0.25).ok(),
            OutputFixture::TruePeakOver => {
                OutputLevelMeasurement::new_with_true_peak(0.75, 0.5, 1.023_292_9, 0.5).ok()
            }
            OutputFixture::OverPulse if pulse_active => {
                OutputLevelMeasurement::new(1.412_537_5, 0.25).ok()
            }
            OutputFixture::OverPulse => OutputLevelMeasurement::new(0.25, 0.2).ok(),
            OutputFixture::FullScale => OutputLevelMeasurement::new(1., 1.).ok(),
        }
    }

    fn update_waveform(&mut self) {
        let table = self.session.draft().value("osc1.table");
        let Some(recipe) = table
            .as_ref()
            .and_then(Value::as_str)
            .and_then(recipes::find)
        else {
            self.waveform.clear();
            return;
        };
        if self.frames.as_ref().is_none_or(|f| f.name != recipe.name) {
            self.frames = Some(Frames::build(recipe));
            self.frame_position = None;
        }
        let position = self.session.draft().plain("osc1.pos").unwrap_or_default() as f32;
        if self.frame_position != Some(position)
            && let Some(frames) = &self.frames
        {
            self.waveform = frames.samples(position);
            self.frame_position = Some(position);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.update_waveform();
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(theme::TEXT_DIM, &self.notice);
        });
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(theme::TEXT_DIM, "Host output measurement fixture");
            ui.selectable_value(
                &mut self.output_fixture,
                OutputFixture::Unavailable,
                "Unavailable",
            );
            ui.selectable_value(&mut self.output_fixture, OutputFixture::Within, "Within");
            ui.selectable_value(
                &mut self.output_fixture,
                OutputFixture::TruePeakOver,
                "True over",
            );
            ui.selectable_value(
                &mut self.output_fixture,
                OutputFixture::OverPulse,
                "Over pulse",
            );
            ui.selectable_value(
                &mut self.output_fixture,
                OutputFixture::FullScale,
                "Full scale",
            );
            if self.output_fixture == OutputFixture::OverPulse
                && ui.button("Feed +3 dBFS pulse").clicked()
            {
                self.output_pulse_frames = 45;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(theme::TEXT_DIM, "LFO rate context fixture");
            for bpm in [60., 112., 120., 180.] {
                ui.selectable_value(&mut self.lfo_bpm, bpm, format!("{bpm:.0} BPM"));
            }
            ui.selectable_value(&mut self.lfo_transport_playing, false, "Stopped");
            ui.selectable_value(&mut self.lfo_transport_playing, true, "Playing");
        });
        if let Ok(context) = LfoRateContext::new(
            self.lfo_bpm,
            if self.lfo_transport_playing {
                LfoTransportState::Playing
            } else {
                LfoTransportState::Stopped
            },
        ) {
            self.editor.set_lfo_rate_context(context);
        }
        let output_levels = self.next_output_measurement();
        if self.output_pulse_frames > 0 {
            ui.ctx().request_repaint();
        }
        ui.separator();
        if let Err(error) = self.session.validate(&self.track, self.revision) {
            self.notice = format!("Editor source invalidated: {error}");
            return;
        }
        self.sync_mappings();
        let inputs = Inputs {
            presets: &self.presets,
            waveform: &self.waveform,
            mappings: &self.mappings,
        };
        let (window_focused, close_requested) =
            ui.input(|input| (input.focused, input.viewport().close_requested()));
        if close_requested {
            self.editor.audition_host_close();
        } else if !window_focused {
            self.editor.audition_host_blur();
        }
        if let Some(action) =
            self.editor
                .show_with_output_levels(ui, self.session.draft_mut(), inputs, output_levels)
        {
            self.notice = match action {
                Action::Apply(_) => match self.install_applied_draft() {
                    Ok(message) => message,
                    Err(error) => format!("Apply rejected before host mutation: {error}"),
                },
                Action::Cancel => "Cancelled · native slot unchanged".into(),
            };
        }
        if let Some(preset) = self.editor.take_save_preset_request() {
            self.notice = self.save_custom_preset(preset);
        }
        let keybed = self.editor.take_keybed_intents();
        if !keybed.is_empty() {
            self.notice = format!(
                "Keybed intent · {} · host voice routing required",
                keybed
                    .iter()
                    .map(keybed_intent_summary)
                    .collect::<Vec<_>>()
                    .join(" → ")
            );
        }
        let audition = self.editor.take_audition_intents();
        if !audition.is_empty() {
            self.notice = format!(
                "Audition intent · {} · host playback routing required",
                audition
                    .iter()
                    .map(audition_intent_summary)
                    .collect::<Vec<_>>()
                    .join(" → ")
            );
        }
        self.sync_mappings();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_preset_save_inserts_once_and_rechecks_conflicts() {
        let mut app = App::new().unwrap();
        app.session
            .draft_mut()
            .set_plain("osc1.pos", 0.625)
            .unwrap();
        let library_len = app.presets.len();
        let preset = rizz_ui::vm::forge::browser::custom_preset_from_draft(
            "Harness Bass",
            app.session.draft(),
            &app.mappings,
            &app.presets,
        )
        .unwrap();

        let notice = app.save_custom_preset(preset.clone());
        assert!(notice.contains("Saved custom preset Harness Bass"));
        assert_eq!(app.presets.len(), library_len + 1);
        assert_eq!(app.presets.last().unwrap().patch, preset.patch);

        let duplicate = app.save_custom_preset(preset);
        assert!(duplicate.contains("already exists"));
        assert_eq!(app.presets.len(), library_len + 1);
    }

    #[test]
    fn performance_mappings_follow_preset_across_apply() {
        let mut app = App::new().unwrap();
        assert!(!app.mappings.is_empty());
        let without_macros = app
            .presets
            .iter()
            .find(|p| p.mappings.is_empty())
            .expect("factory bank should include presets without macros")
            .clone();
        app.session.draft_mut().select(&without_macros).unwrap();
        app.sync_mappings();
        assert!(app.mappings.is_empty());
        app.install_applied_draft().unwrap();
        app.sync_mappings();
        assert!(app.mappings.is_empty());
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Forge shared editor harness")
            .with_inner_size([
                embedding::EMBEDDING_PREFERENCE.preferred_logical_size.width,
                // The embedding preference is the Forge editor's content size.
                // This development harness adds its own measurement-fixture rows
                // above the editor, so the outer window must budget for them
                // instead of taking that space away from the embedded surface.
                embedding::EMBEDDING_PREFERENCE
                    .preferred_logical_size
                    .height
                    + 72.,
            ])
            .with_min_inner_size([
                embedding::EMBEDDING_PREFERENCE.minimum_logical_size.width,
                embedding::EMBEDDING_PREFERENCE.minimum_logical_size.height,
            ]),
        ..Default::default()
    };
    eframe::run_native(
        "forge-shared-editor-harness",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::new(App::new().map_err(|e| e.to_string())?))
        }),
    )
}
