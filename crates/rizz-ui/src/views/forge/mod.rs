//! V10: immediate-mode projection of the local patch, with no document writes.
use crate::vm::forge::{
    Mapping, WOBBLE_RATES,
    analysis::LfoShape,
    browser::{
        FactoryBrowserItem, PresetBrowseKey, PresetBrowser, custom_preset_from_draft,
        factory_browser_frame, factory_browser_view, new_custom_preset_name,
        scoped_factory_metadata_query,
    },
    compare::{DRAFT_COMPARE_LABEL, DraftCompare, DraftComparePhase},
    control as forge_control,
    envelope::{EnvelopeDrag, EnvelopeHandle, envelope_adsr_required_height, envelope_adsr_view},
    filter::{FilterDrag, FilterFrequencyEdit},
    keybed::{
        Keybed, KeybedControlKind, KeybedControlView, KeybedFrame, KeybedIntent, KeybedKeyMarker,
        KeybedKeyView, KeybedOwner, KeybedPhysicalKey, KeybedPointerButton, keybed_frame,
        keybed_hit_key, keybed_required_height, keybed_view,
    },
    lfo::{LfoRateContext, LfoSyncToFreeConversion},
    macro_strip::{macro_strip_required_height, macro_strip_view},
    modulation::destinations,
    peak::OutputLevelMeasurement,
    performance::performance_mapping_view,
    replacement::{
        ReplacementAction, ReplacementConfirmation, ReplacementDraftSnapshot,
        ReplacementFocusTarget,
    },
    touch::{
        AuditionControlKind, AuditionControlView, AuditionHoldToken, AuditionIntent, AuditionTouch,
        audition_touch_required_height, audition_touch_view,
    },
};
use crate::{
    theme::{
        self,
        signal::{AQUA, LILAC},
    },
    vm::forge::{Action, Draft, Inputs, Preset},
    widgets::Knob,
};
use egui::{Align2, Color32, RichText, Stroke, Ui, pos2, vec2};
use rizz_core::params::ParamUnit;
use rizz_dsp::forge::params::{Taper, V1};
use serde_json::json;
use std::collections::HashMap;
mod modulation;
mod peak;
mod scalar;
mod sound;
pub use scalar::{ScalarChange, ScalarOutcome, scalar_slider, scalar_slider_with_travel};
#[cfg(test)]
mod tests;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Instrument,
    Playable,
    Oscillators,
    Filter,
    Mod,
}

pub(super) enum DirectDrag {
    Oscillator {
        transaction: forge_control::ScalarTransaction,
        number: usize,
        origin: egui::Pos2,
        width: f32,
    },
    Envelope {
        drag: EnvelopeDrag,
        number: usize,
        origin: egui::Pos2,
        width: f32,
        height: f32,
        preview_total_seconds: f32,
    },
    Filter {
        drag: FilterDrag,
        number: usize,
        origin: egui::Pos2,
        width: f32,
        height: f32,
    },
    FilterFrequency {
        edit: FilterFrequencyEdit,
        number: usize,
        origin: egui::Pos2,
        width: f32,
    },
}

pub(super) fn oscillator_position_marker(ui: &Ui, rect: egui::Rect, position: f32, color: Color32) {
    let x = rect.left() + rect.width() * position.clamp(0., 1.);
    let painter = ui.painter_at(rect);
    painter.line_segment(
        [pos2(x, rect.top() + 4.), pos2(x, rect.bottom() - 4.)],
        Stroke::new(1., color.gamma_multiply(0.72)),
    );
    painter.circle(
        pos2(x, rect.center().y),
        4.5,
        theme::BG,
        Stroke::new(1.5, color),
    );
}

#[derive(Default)]
pub struct Editor {
    pub page: Page,
    error: Option<String>,
    browser: PresetBrowser,
    browser_scrolled_cursor: Option<usize>,
    replacement_confirmation: ReplacementConfirmation,
    replacement_baseline: Option<ReplacementDraftSnapshot>,
    replacement_return_focus_id: Option<egui::Id>,
    replacement_restore_focus: Option<egui::Id>,
    preset_keyboard_scope: bool,
    preset_picker_was_open: bool,
    preset_browser_interaction_active: bool,
    pending_playable_focus: Option<egui::Id>,
    save_name: String,
    save_preset_request: Option<crate::vm::forge::Preset>,
    custom_preset_capture: bool,
    draft_compare: DraftCompare,
    pending_compare_restore_focus: bool,
    pending_compare_entry_focus: bool,
    matrix_pending_focus: Option<(u64, String)>,
    sound: sound::Cache,
    direct_drag: Option<DirectDrag>,
    rotary_transactions: HashMap<String, forge_control::ScalarTransaction>,
    output_peaks: crate::vm::forge::peak::OutputPeakMeter,
    keybed_enabled: bool,
    keybed: Keybed,
    keybed_intents: Vec<KeybedIntent>,
    keybed_space_pedal: bool,
    keybed_pedal_focused: bool,
    keybed_touch_owners: std::collections::BTreeMap<(u64, u64), u64>,
    keybed_next_touch_owner: u64,
    audition_touch_enabled: bool,
    audition_touch: AuditionTouch,
    audition_intents: Vec<AuditionIntent>,
    audition_pointer_holds: HashMap<egui::Id, AuditionHoldToken>,
    audition_cancelled_pointer_ids: std::collections::HashSet<egui::Id>,
    audition_latched_hold: Option<(egui::Id, AuditionHoldToken)>,
    lfo_rate_context: LfoRateContext,
    lfo_rate_context_host_supplied: bool,
    lfo_sync_to_free: [Option<LfoSyncToFreeConversion>; 4],
    lfo: usize,
    env: usize,
}

fn production_rotary_control(key: &str) -> bool {
    forge_control::rotary_control_caption(key).is_some()
}

fn keybed_state_fill(black: bool, active: bool, sustained: bool) -> Color32 {
    let base = if black {
        Color32::from_rgb(0x10, 0x13, 0x1A)
    } else {
        Color32::from_rgb(0xC9, 0xD1, 0xDE)
    };
    if active {
        if black {
            LILAC.gamma_multiply(0.58)
        } else {
            AQUA.gamma_multiply(0.62)
        }
    } else if sustained {
        theme::WARNING.gamma_multiply(if black { 0.52 } else { 0.58 })
    } else {
        base
    }
}

fn keybed_overlay_color(fill: Color32) -> Color32 {
    if theme::contrast_ratio(theme::BG, fill) >= theme::contrast_ratio(theme::TEXT, fill) {
        theme::BG
    } else {
        theme::TEXT
    }
}

impl Editor {
    /// Update the host-supplied musical tempo and transport state used for
    /// fixed-division LFO rate conversion. Hosts with a live transport should
    /// call this whenever either changes before rendering. The default display
    /// context is the canonical 120 BPM stopped project state, but conversion
    /// writes treat tempo as unavailable until this method supplies the real
    /// host tempo; otherwise a synchronized-to-free commit could preserve the
    /// wrong period in projects away from 120 BPM.
    pub fn set_lfo_rate_context(&mut self, rate_context: LfoRateContext) {
        self.lfo_rate_context = rate_context;
        self.lfo_rate_context_host_supplied = true;
    }

    /// Mark host tempo as unavailable and restore the display-only default
    /// context. Captured synchronized-to-free previews then refuse commit
    /// instead of treating the fallback display tempo as real host evidence.
    pub fn clear_lfo_rate_context(&mut self) {
        self.lfo_rate_context = LfoRateContext::default();
        self.lfo_rate_context_host_supplied = false;
    }

    /// Opt in to rendering custom-preset capture controls. Hosts must only
    /// enable this when they drain [`Self::take_save_preset_request`] and own
    /// library persistence; the default hides the controls so an embedded host
    /// cannot expose a silently inert Save button.
    pub fn with_custom_preset_capture(mut self, enabled: bool) -> Self {
        self.custom_preset_capture = enabled;
        self
    }

    /// Drain a validated custom-preset capture requested by the reference UI.
    /// This is intentionally outside `Action`: hosts own library insertion,
    /// persistence and document publication, so treating it as a document edit
    /// would force consumers to handle a non-document action in exhaustive
    /// `Apply`/`Cancel` routing.
    pub fn take_save_preset_request(&mut self) -> Option<crate::vm::forge::Preset> {
        self.save_preset_request.take()
    }

    /// Opt in to rendering the playable keybed. Hosts must only enable this
    /// when they drain [`Self::take_keybed_intents`] and route the requests to
    /// real Forge voice playback; the default hides it so an embedded host
    /// cannot expose silently inert piano keys.
    pub fn with_keybed(mut self, enabled: bool) -> Self {
        self.keybed_enabled = enabled;
        self
    }

    /// Drain host-consumable keybed voice intents in emission order. These are
    /// not document edits, undo steps, patch mutations or scheduled audio.
    pub fn take_keybed_intents(&mut self) -> Vec<KeybedIntent> {
        std::mem::take(&mut self.keybed_intents)
    }

    /// Host focus/visibility loss must retire every open keybed hold. Unknown
    /// or already-released owners are idempotent no-ops in the canonical model.
    pub fn keybed_host_blur(&mut self) {
        self.keybed_touch_owners.clear();
        self.keybed_space_pedal = false;
        self.keybed_pedal_focused = false;
        let intents = self.keybed.blur();
        self.queue_keybed_intents(intents);
    }

    /// Host editor close/teardown uses the same deterministic all-holds-off
    /// cleanup as blur.
    pub fn keybed_host_close(&mut self) {
        self.keybed_touch_owners.clear();
        self.keybed_space_pedal = false;
        self.keybed_pedal_focused = false;
        let intents = self.keybed.close();
        self.queue_keybed_intents(intents);
    }

    fn queue_keybed_intents(&mut self, intents: impl IntoIterator<Item = KeybedIntent>) {
        self.keybed_intents.extend(intents);
    }

    fn keybed_touch_owner(&mut self, device: egui::TouchDeviceId, id: egui::TouchId) -> u64 {
        let key = (device.0, id.0);
        if let Some(owner) = self.keybed_touch_owners.get(&key) {
            return *owner;
        }
        // Mouse is owner zero and assistive taps are owner one. Touch contacts
        // are allocated collision-free owners in the high-bit namespace rather
        // than hashing device/id pairs together.
        let sequence = if self.keybed_next_touch_owner == 0 {
            1
        } else {
            self.keybed_next_touch_owner
        };
        self.keybed_next_touch_owner = sequence.wrapping_add(1);
        let owner = (1_u64 << 63) | sequence;
        self.keybed_touch_owners.insert(key, owner);
        owner
    }

    fn release_keybed_touch_owner(&mut self, device: egui::TouchDeviceId, id: egui::TouchId) {
        self.keybed_touch_owners.remove(&(device.0, id.0));
    }

    /// Opt in to rendering audition-touch controls. Hosts must only enable
    /// this when they drain [`Self::take_audition_intents`] and route the
    /// requests to real Forge voice playback; the default hides the controls
    /// so an embedded host cannot expose a silently inert Hold or Compare.
    pub fn with_audition_touch(mut self, enabled: bool) -> Self {
        self.audition_touch_enabled = enabled;
        self
    }

    /// Drain host-consumable note audition intents in emission order. These
    /// are deliberately outside `Action`: they are not document edits, undo
    /// steps or patch mutations. Hosts own playback routing and scheduling.
    pub fn take_audition_intents(&mut self) -> Vec<AuditionIntent> {
        std::mem::take(&mut self.audition_intents)
    }

    /// Host focus/visibility loss must retire every open hold. Unknown or
    /// already-released holds are idempotent no-ops in the canonical model.
    pub fn audition_host_blur(&mut self) {
        self.audition_pointer_holds.clear();
        self.audition_cancelled_pointer_ids.clear();
        self.audition_latched_hold = None;
        let intents = self.audition_touch.blur();
        self.queue_audition_intents(intents);
    }

    /// Host editor close/teardown uses the same deterministic all-holds-off
    /// cleanup as blur. Compare requests are bounded phrases and have no open
    /// hold token to cancel.
    pub fn audition_host_close(&mut self) {
        self.audition_pointer_holds.clear();
        self.audition_cancelled_pointer_ids.clear();
        self.audition_latched_hold = None;
        let intents = self.audition_touch.close();
        self.queue_audition_intents(intents);
    }

    fn queue_audition_intents(&mut self, intents: impl IntoIterator<Item = AuditionIntent>) {
        self.audition_intents.extend(intents);
    }

    pub fn show(&mut self, ui: &mut Ui, draft: &mut Draft, inputs: Inputs<'_>) -> Option<Action> {
        self.show_with_output_levels(ui, draft, inputs, None)
    }

    /// Render the reference editor with optional host-supplied stereo output
    /// peak magnitudes. `None` deliberately renders measurement as
    /// unavailable; no patch or resonance inference is substituted.
    pub fn show_with_output_levels(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        inputs: Inputs<'_>,
        output_levels: Option<OutputLevelMeasurement>,
    ) -> Option<Action> {
        let mut action = None;
        if self.page != Page::Playable || !ui.input(|input| input.focused) {
            self.keybed_host_blur();
        }
        if self.page != Page::Playable {
            self.audition_host_blur();
        }
        if let Some(measurement) = output_levels {
            if let Err(error) = self.output_peaks.observe(measurement) {
                self.error = Some(error);
            }
        } else {
            self.output_peaks.mark_unavailable();
        }
        if let Err(error) = self.draft_compare.sync(draft) {
            self.error = Some(error);
        }
        ui.push_id(("Forge", draft.target()), |ui| {
            ui.spacing_mut().item_spacing = vec2(10., 9.);
            ui.spacing_mut().button_padding = vec2(12., 7.);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("FORGE").size(24.).strong().color(AQUA));
                for (page, label) in [
                    (Page::Instrument, "Instrument"),
                    (Page::Playable, "Playable"),
                    (Page::Oscillators, "Oscillators"),
                    (Page::Filter, "Filter"),
                    (Page::Mod, "Mod"),
                ] {
                    ui.selectable_value(&mut self.page, page, label);
                }
                ui.separator();
                if ui
                    .add_enabled(
                        draft.dirty(),
                        egui::Button::new(RichText::new("Apply").color(LILAC)),
                    )
                    .on_hover_text("Submit the patch and regenerate its backing")
                    .clicked()
                {
                    action = draft.request().map(Action::Apply);
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Discard all changes to this patch")
                    .clicked()
                {
                    draft.cancel();
                    self.error = None;
                    action = Some(Action::Cancel);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.strong(draft.name());
                let factory_state = draft.factory_modification();
                let factory_color = if factory_state
                    == crate::vm::forge::FactoryModification::Modified
                {
                    LILAC
                } else {
                    theme::TEXT_DIM
                };
                describe(
                    ui.colored_label(factory_color, factory_state.visual_caption()),
                    factory_state.visual_caption(),
                    &draft.factory_accessibility_status(),
                );
                let edit_state = draft.edit_state();
                describe(
                    ui.colored_label(theme::TEXT_DIM, edit_state.visual_caption()),
                    edit_state.visual_caption(),
                    &draft.accessibility_status(),
                );
                self.draft_compare_entry(ui, draft);
                if let Some(key) = draft.last_touched() {
                    ui.colored_label(LILAC, format!("Automation · {key}"));
                }
                if draft.shaper_requested() {
                    let help = "Keep filter 1 drive and leave all Shaper inserts unchanged. Use this if multiple Shapers are enabled.";
                    let label = "Unlink Grit from Shaper";
                    if describe(ui.button(label), label, help).clicked() {
                        draft.unlink_shaper();
                    }
                }
                if let Some(error) = &self.error {
                    describe(ui.colored_label(theme::WARNING, error), error, error);
                }
            });
            if self.direct_drag.is_some() && !ui.input(|input| input.focused) {
                self.focus_escape_direct_drag(draft);
            } else if self.direct_drag.is_some()
                && ui.input(|input| input.key_pressed(egui::Key::Escape))
            {
                self.cancel_direct_drag(draft);
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(("forge-page", self.page))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.draft_compare_panel(ui, draft);
                    match self.page {
                        Page::Instrument => self.instrument_page(ui, draft, inputs),
                        Page::Playable => self.playable_page(ui, draft),
                        Page::Oscillators | Page::Filter => self.sound_page(ui, draft),
                        Page::Mod => self.modulation(ui, draft),
                    }
                });
        });
        action
    }

    fn draft_compare_entry(&mut self, ui: &mut Ui, draft: &mut Draft) {
        if !draft.dirty() || self.draft_compare.comparing() {
            return;
        }
        let compare_help = "Inspect canonical differences from the loaded patch without changing, canceling or applying the draft.";
        let compare_response = describe(
            ui.button(RichText::new(DRAFT_COMPARE_LABEL).color(AQUA)),
            DRAFT_COMPARE_LABEL,
            compare_help,
        );
        if self.pending_compare_entry_focus {
            compare_response.request_focus();
            self.pending_compare_entry_focus = false;
        }
        if compare_response.clicked() {
            match self.draft_compare.begin(draft) {
                Ok(true) => self.pending_compare_restore_focus = true,
                Ok(false) => {}
                Err(error) => self.error = Some(error),
            }
        }
    }

    fn draft_compare_panel(&mut self, ui: &mut Ui, draft: &mut Draft) {
        if !self.draft_compare.comparing() {
            return;
        }
        let view = match self.draft_compare.view(draft) {
            Ok(view) => view,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        if view.phase != DraftComparePhase::LoadedPatch {
            return;
        }
        card(ui, "COMPARE  /  LOADED PATCH", |ui| {
            ui.horizontal_wrapped(|ui| {
                let restore_help = "Return focus and inspection to the current draft. This does not cancel edits or apply the patch.";
                let restore = describe(
                    ui.button(&view.restore_label),
                    &view.restore_label,
                    restore_help,
                );
                if self.pending_compare_restore_focus {
                    restore.request_focus();
                    restore.scroll_to_me(None);
                    self.pending_compare_restore_focus = false;
                }
                if restore.clicked() {
                    match self.draft_compare.restore(draft) {
                        Ok(true) => self.pending_compare_entry_focus = true,
                        Ok(false) => {}
                        Err(error) => self.error = Some(error),
                    }
                }
                describe(
                    ui.colored_label(theme::TEXT_DIM, &view.status_text),
                    &view.status_text,
                    &view.accessibility_text,
                );
            });
            if view.changes.is_empty() {
                ui.colored_label(
                    theme::TEXT_DIM,
                    "No canonical scalar differences; topology or representation changed",
                );
            } else {
                egui::Grid::new(ui.scope_id().with("draft-compare-values"))
                    .num_columns(3)
                    .spacing(vec2(14., 5.))
                    .show(ui, |ui| {
                        for change in &view.changes {
                            ui.label(change.key);
                            ui.colored_label(theme::TEXT_DIM, format!("loaded {}", change.loaded));
                            ui.colored_label(AQUA, format!("draft {}", change.draft));
                            ui.end_row();
                        }
                    });
                if view.omitted_change_count > 0 {
                    ui.colored_label(
                        theme::TEXT_DIM,
                        format!("+ {} more scalar changes", view.omitted_change_count),
                    );
                }
            }
            let mut topology = Vec::new();
            if view.route_change_count > 0 {
                topology.push(format!("{} route changes", view.route_change_count));
            }
            if view.rate_pattern_change_count > 0 {
                topology.push(format!(
                    "{} rate pattern changes",
                    view.rate_pattern_change_count
                ));
            }
            if view.preset_identity_changed {
                topology.push("preset identity changed".into());
            }
            if !topology.is_empty() {
                ui.colored_label(LILAC, topology.join(" · "));
            }
        });
    }

    fn shared_scalar(&mut self, ui: &mut Ui, draft: &mut Draft, key: &str, caption: &str) {
        let travel = draft.modulation_travel(key);
        if let Some(outcome) = scalar_slider_with_travel(ui, draft, key, caption, travel)
            && let Some(error) = outcome.error
        {
            self.error = Some(error);
        }
        destination_feedback(ui, draft, key);
    }

    fn overview_oscillator(&mut self, ui: &mut Ui, draft: &mut Draft, waveform: &[f32]) {
        ui.colored_label(AQUA, RichText::new("OSCILLATOR 01").strong());
        self.control(ui, draft, "osc1.table", "Wavetable");
        self.shared_scalar(ui, draft, "osc1.pos", "Position");
        self.shared_scalar(ui, draft, "osc1.level", "Level");
        if waveform.is_empty() {
            ui.colored_label(theme::TEXT_DIM, "Preparing waveform preview…");
        } else {
            let touch_active = ui.input(|input| input.any_touches());
            let plot_response = if touch_active {
                plot(ui, waveform, 74., AQUA)
            } else {
                plot_interactive(ui, waveform, 74., AQUA).on_hover_cursor(egui::CursorIcon::Grab)
            };
            let help = if touch_active {
                "Interpolated wavetable frame at the current oscillator position. Use the Position control for touch adjustment so vertical swipes remain available for scrolling."
            } else {
                "Interpolated wavetable frame at the current oscillator position. Drag horizontally to sweep the canonical table position; Escape cancels the drag."
            };
            let response = describe(plot_response, "Oscillator 1 waveform preview", help);
            oscillator_position_marker(
                ui,
                response.rect,
                draft.plain("osc1.pos").unwrap_or_default() as f32,
                AQUA,
            );
            self.oscillator_direct(ui, draft, 1, &response);
        }
    }

    fn overview_filter(&mut self, ui: &mut Ui, draft: &mut Draft) {
        ui.colored_label(LILAC, RichText::new("FILTER 01").strong());
        self.control(ui, draft, "filter1.mode", "Response");
        self.shared_scalar(ui, draft, "filter1.cutoff", "Cutoff");
        self.shared_scalar(ui, draft, "filter1.resonance", "Resonance");
        self.filter_plot(ui, draft, 1, 92., LILAC);
        ui.colored_label(theme::TEXT_DIM, "20 Hz – 20 kHz · ±36 dB");
    }

    fn overview_envelope(&mut self, ui: &mut Ui, draft: &mut Draft) {
        ui.colored_label(AQUA, RichText::new("ENVELOPE 01").strong());
        for (key, label) in [
            ("env1.attack", "Attack"),
            ("env1.decay", "Decay"),
            ("env1.sustain", "Sustain"),
            ("env1.release", "Release"),
        ] {
            self.shared_scalar(ui, draft, key, label);
        }
        self.envelope_plot(ui, draft, 1, 92., AQUA);
        ui.colored_label(theme::TEXT_DIM, "Canonical DSP preview · 0.25 s hold");
    }

    fn modulation_overview_card(&mut self, ui: &mut Ui, draft: &mut Draft) {
        card(ui, "MODULATION  /  ROUTES", |ui| {
            let wide = ui.available_width() >= 860.;
            let body = |ui: &mut Ui, editor: &mut Editor| {
                let mut rows: Vec<_> = destinations()
                    .iter()
                    .flat_map(|descriptor| draft.routes_to(descriptor.key))
                    .collect();
                rows.sort_by_key(|row| row.slot);
                rows.dedup_by_key(|row| row.slot);
                if rows.is_empty() {
                    ui.colored_label(theme::TEXT_DIM, "No active modulation routes");
                } else {
                    egui::Grid::new(ui.scope_id().with("modulation-routes"))
                        .num_columns(4)
                        .spacing(vec2(14., 6.))
                        .show(ui, |ui| {
                            for row in rows.iter().take(8) {
                                ui.colored_label(AQUA, format!("{:02}", row.slot));
                                let source = row.via.map_or_else(
                                    || row.source.to_owned(),
                                    |via| format!("{} via {via}", row.source),
                                );
                                ui.label(source);
                                ui.label(format!("→ {}", row.destination));
                                ui.colored_label(LILAC, feedback_depth(row));
                                ui.end_row();
                            }
                        });
                    if rows.len() > 8 {
                        ui.colored_label(
                            theme::TEXT_DIM,
                            format!("+ {} more routes", rows.len() - 8),
                        );
                    }
                }
                if describe(
                    ui.button("Edit modulation"),
                    "Edit modulation",
                    "Open the full modulation matrix and LFO editor.",
                )
                .clicked()
                {
                    editor.page = Page::Mod;
                }
            };
            let lfo = |ui: &mut Ui, editor: &mut Editor| {
                ui.horizontal_wrapped(|ui| {
                    for i in 0..4 {
                        ui.selectable_value(&mut editor.lfo, i, format!("LFO {}", i + 1));
                    }
                });
                let number = editor.lfo + 1;
                let source = format!("lfo{number}");
                if let Some(shape) = LfoShape::read(draft, number) {
                    if let Some(samples) = shape.waveform(160) {
                        describe(
                            plot(ui, &samples, 54., AQUA),
                            &format!("{source} overview waveform"),
                            "Canonical modulation waveform preview at 120 BPM.",
                        );
                        if shape.has_gate_motion()
                            && let Some(gate) = shape.gate(96)
                        {
                            describe(
                                plot_positive(ui, &gate, 14., LILAC),
                                &format!("{source} overview delay and fade"),
                                "Canonical modulation activation depth, including delay and fade.",
                            );
                        }
                    } else {
                        ui.colored_label(theme::TEXT_DIM, "Rate pattern active — see Mod page");
                    }
                }
                source_feedback(ui, draft, &source);
            };
            if wide {
                ui.columns(2, |cols| {
                    body(&mut cols[0], self);
                    lfo(&mut cols[1], self);
                });
            } else {
                body(ui, self);
                ui.separator();
                lfo(ui, self);
            }
        });
    }

    fn instrument_overview(&mut self, ui: &mut Ui, draft: &mut Draft, waveform: &[f32]) {
        card(ui, "INSTRUMENT  /  OSC · FILTER · ENV", |ui| {
            if ui.available_width() >= 960. {
                ui.columns(3, |cols| {
                    self.overview_oscillator(&mut cols[0], draft, waveform);
                    self.overview_filter(&mut cols[1], draft);
                    self.overview_envelope(&mut cols[2], draft);
                });
            } else {
                self.overview_oscillator(ui, draft, waveform);
                ui.separator();
                self.overview_filter(ui, draft);
                ui.separator();
                self.overview_envelope(ui, draft);
            }
        });
    }

    fn preset_match<'a>(
        &self,
        presets: &'a [Preset],
        match_index: usize,
        expected_name: &str,
    ) -> Result<&'a Preset, String> {
        let matches = self.browser.matching_indices(presets);
        let preset_index = *matches
            .get(match_index)
            .ok_or("Stale Forge preset browser row")?;
        let preset = &presets[preset_index];
        if preset.name != expected_name {
            return Err("Stale Forge preset browser row".into());
        }
        Ok(preset)
    }

    fn request_preset_activation(
        &mut self,
        draft: &Draft,
        preset: &Preset,
        presets: &[Preset],
        return_focus: ReplacementFocusTarget,
        focus_id: Option<egui::Id>,
    ) -> Result<ReplacementAction, String> {
        let baseline = self
            .replacement_baseline
            .clone()
            .unwrap_or_else(|| ReplacementDraftSnapshot::capture(draft));
        let assessment = self.replacement_confirmation.request_snapshot_current(
            &baseline,
            draft,
            preset,
            presets,
            return_focus,
        )?;
        if assessment.action == ReplacementAction::Confirm {
            self.replacement_return_focus_id = focus_id;
        }
        Ok(assessment.action)
    }

    /// Explicit filtered-row activation. Returns true when the reference
    /// picker should close immediately; destructive activation is nonmutating
    /// and continues through the pending confirmation prompt.
    fn activate_preset_match(
        &mut self,
        draft: &mut Draft,
        presets: &[Preset],
        match_index: usize,
        expected_name: &str,
        focus_id: Option<egui::Id>,
    ) -> Result<bool, String> {
        if self.replacement_confirmation.pending_view().is_some() {
            return Ok(false);
        }
        let preset = self.preset_match(presets, match_index, expected_name)?;
        let return_focus = ReplacementFocusTarget::PresetRow {
            match_index: Some(match_index),
            preset_name: expected_name.to_owned(),
        };
        match self.request_preset_activation(draft, preset, presets, return_focus, focus_id)? {
            ReplacementAction::Confirm => Ok(false),
            ReplacementAction::NoopSamePreset => {
                self.browser.clear_query_to_selection(presets, draft.name());
                Ok(true)
            }
            ReplacementAction::SelectNow => {
                self.browser
                    .choose_match_named(draft, presets, match_index, expected_name)?;
                self.replacement_baseline = Some(ReplacementDraftSnapshot::capture(draft));
                Ok(true)
            }
        }
    }

    /// Render the pending replacement prompt. Cancellation is first in focus
    /// order, nonmutating, and restores the activating host focus object when
    /// the reference host has one; row-keyboard cancellation falls back to the
    /// canonical cursor row reveal/focus path.
    fn show_replacement_confirmation(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        picker_id: Option<egui::Id>,
        escape_pressed: bool,
    ) {
        // A host Apply/Cancel/undo or session rebind invalidates the decision
        // subject. Drop the stale prompt before any presentation or confirm
        // button can act on the discarded draft state.
        let _ = self
            .replacement_confirmation
            .cancel_if_subject_changed(draft);
        let Some(assessment) = self.replacement_confirmation.pending_view().cloned() else {
            return;
        };
        ui.separator();
        // Other fixed-width instrument sections can legitimately expand the
        // vertical scroll area's content width beyond its visible viewport.
        // Confirmation copy is safety-critical, so bind this warning to the
        // visible clip width instead of that expanded layout width. Preserve
        // the current left inset symmetrically when clipping is active.
        let clip = ui.clip_rect();
        let mut warning_bounds = ui.cursor();
        let left_inset = (warning_bounds.min.x - clip.min.x).max(0.);
        warning_bounds.max.x = warning_bounds.max.x.min(clip.max.x - left_inset - 1.);
        ui.scope_builder(egui::UiBuilder::new().max_rect(warning_bounds), |ui| {
            egui::Frame::new()
            .fill(theme::BG)
            .stroke(Stroke::new(1., theme::WARNING.gamma_multiply(0.55)))
            .corner_radius(8)
            .inner_margin(10)
            .show(ui, |ui| {
                let title =
                    ui.colored_label(theme::WARNING, RichText::new(&assessment.title).strong());
                describe(title, &assessment.title, &assessment.accessibility_text);
                let body = ui.add(egui::Label::new(&assessment.body).wrap());
                describe(
                    body,
                    "Preset replacement consequences",
                    &assessment.accessibility_text,
                );
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    let cancel = describe(
                        ui.button(&assessment.cancel_label),
                        &assessment.cancel_label,
                        "Cancel replacement without changing the draft and return focus to the activating preset control.",
                    );
                    if cancel.clicked() || escape_pressed {
                        if let Some(cancellation) = self.replacement_confirmation.cancel() {
                            self.browser_scrolled_cursor = None;
                            self.replacement_restore_focus =
                                self.replacement_return_focus_id.take();
                            if matches!(
                                cancellation.return_focus,
                                ReplacementFocusTarget::PresetRow { .. }
                            ) && let Some(id) = picker_id
                            {
                                egui::Popup::open_id(ui.ctx(), id.with("popup"));
                            }
                        }
                        return;
                    }
                    let confirm = describe(
                        ui.button(&assessment.confirm_label),
                        &assessment.confirm_label,
                        "Confirm replacement and discard the sound described by this warning.",
                    );
                    if confirm.clicked()
                        && let Some(candidate) = self.replacement_confirmation.confirm()
                    {
                        match self.browser.choose(draft, &candidate) {
                            Ok(_) => {
                                self.replacement_baseline =
                                    Some(ReplacementDraftSnapshot::capture(draft));
                                self.replacement_return_focus_id = None;
                                if let Some(id) = picker_id {
                                    egui::Popup::close_id(ui.ctx(), id.with("popup"));
                                }
                            }
                            Err(error) => self.error = Some(error),
                        }
                    }
                });
            });
        });
    }

    fn instrument_page(&mut self, ui: &mut Ui, draft: &mut Draft, inputs: Inputs<'_>) {
        card(ui, "PRESETS", |ui| {
            let mut replacement_confirmation_context = None;
            ui.horizontal_wrapped(|ui| {
                let narrow = ui.available_width() < 540.;
                let wide = ui.available_width() >= 900.;
                let mut query_text = self.browser.query().to_owned();
                let picker_width = if narrow {
                    240.
                } else if wide {
                    360.
                } else {
                    300.
                };
                let browser_frame = factory_browser_frame(picker_width, 240.).ok();
                let picker_query = self.browser.query().to_owned();
                let picker_id = ui.make_persistent_id(egui::IdSalt::new((
                    "preset picker",
                    picker_query.clone(),
                )));
                let picker_open = egui::ComboBox::is_open(ui.ctx(), picker_id);
                if !picker_open {
                    self.browser_scrolled_cursor = None;
                }
                let mut scrolled_cursor = self.browser_scrolled_cursor;
                let escape_pressed = ui.input(|input| input.key_pressed(egui::Key::Escape));
                let browser_view = browser_frame
                    .map(|frame| factory_browser_view(&self.browser, inputs.presets, draft, frame));
                let search = ui.add(
                    egui::TextEdit::singleline(&mut query_text)
                        .desired_width(
                            browser_frame
                                .map(|frame| frame.search_bounds.width)
                                .unwrap_or(if narrow { 112. } else { 192. }),
                        )
                        .hint_text("Find preset"),
                );
                let search_id = search.id;
                let search_is_focused = search.has_focus();
                let search_escape_focused = search_is_focused || search.lost_focus();
                let enter_pressed = preset_enter_pressed(ui);
                let search_focused =
                    search_is_focused || (enter_pressed && search.lost_focus());
                let replacement_pending = self.replacement_confirmation.pending_view().is_some();
                let browser_interaction_active =
                    search_is_focused || picker_open || replacement_pending;
                if !replacement_pending
                    && !browser_interaction_active
                    && !self.preset_browser_interaction_active
                {
                    // Browser preview deliberately mutates the draft for audible
                    // audition. Replacement safety is therefore assessed against
                    // the draft as it was before this browsing interaction began.
                    self.replacement_baseline = Some(ReplacementDraftSnapshot::capture(draft));
                }
                self.preset_browser_interaction_active = browser_interaction_active;
                if search.changed() {
                    self.browser.set_query(query_text);
                }
                describe(
                    search,
                    "Find preset",
                    browser_view
                        .as_ref()
                        .map(|view| view.search_help.as_str())
                        .unwrap_or("Filter presets by name or exact factory metadata."),
                );
                if self.replacement_restore_focus == Some(search_id) {
                    ui.ctx().memory_mut(|memory| memory.request_focus(search_id));
                    self.replacement_restore_focus = None;
                }
                if search_escape_focused && escape_pressed && !replacement_pending {
                    let selected_name = draft.name().to_owned();
                    self.browser
                        .clear_query_to_selection(inputs.presets, &selected_name);
                    ui.ctx().memory_mut(|memory| memory.request_focus(search_id));
                }
                if let Some(view) = &browser_view {
                    let clear = describe(
                        ui.add_enabled(view.clear.enabled, egui::Button::new(&view.clear.label)),
                        &view.clear.accessibility_label,
                        &view.clear.accessibility_help,
                    );
                    if clear.clicked() {
                        let selected_name = draft.name().to_owned();
                        self.browser
                            .clear_query_to_selection(inputs.presets, &selected_name);
                        ui.ctx().memory_mut(|memory| memory.request_focus(search_id));
                    }
                }
                let matches: Vec<_> = self
                    .browser
                    .matching_indices(inputs.presets)
                    .into_iter()
                    .map(|index| &inputs.presets[index])
                    .collect();
                if matches.is_empty() {
                    ui.label(if inputs.presets.is_empty() {
                        "No presets supplied"
                    } else {
                        "No matches"
                    });
                } else {
                    let keyboard_scope =
                        search_focused || (picker_open && self.preset_keyboard_scope);
                    let browse = if keyboard_scope { preset_browse_key(ui) } else { 0 };
                    if keyboard_scope && browse != 0 {
                        if !replacement_pending {
                            let mut probe = self.browser.clone();
                            if let Some(match_index) = probe.move_cursor(matches.len(), browse) {
                                let preset = matches[match_index];
                                let return_focus = if search_focused {
                                    ReplacementFocusTarget::PresetSearch
                                } else {
                                    ReplacementFocusTarget::PresetRow {
                                        match_index: Some(match_index),
                                        preset_name: preset.name.clone(),
                                    }
                                };
                                match self.request_preset_activation(
                                    draft,
                                    preset,
                                    inputs.presets,
                                    return_focus,
                                    search_focused.then_some(search_id),
                                ) {
                                    Ok(ReplacementAction::SelectNow) => {
                                        self.error = self
                                            .browser
                                            .preview_move(draft, inputs.presets, browse)
                                            .err();
                                    }
                                    Ok(ReplacementAction::NoopSamePreset) => {
                                        // Move keyboard navigation without mutating the draft.
                                        self.browser = probe;
                                    }
                                    Ok(ReplacementAction::Confirm) => {
                                        // Move navigation without mutating, then detach the picker
                                        // so the destructive choice is presented as one explicit
                                        // confirmation rather than hidden inside the list.
                                        self.browser = probe;
                                        egui::Popup::close_id(ui.ctx(), picker_id.with("popup"));
                                    }
                                    Err(error) => self.error = Some(error),
                                }
                            }
                        }
                    } else if search_focused
                        && !picker_open
                        && enter_pressed
                        && !replacement_pending
                        && let Some(match_index) = self.browser.submission_index(matches.len())
                    {
                        let preset = matches[match_index];
                        match self.request_preset_activation(
                            draft,
                            preset,
                            inputs.presets,
                            ReplacementFocusTarget::PresetSearch,
                            Some(search_id),
                        ) {
                            Ok(ReplacementAction::SelectNow) => {
                                self.error = self
                                    .browser
                                    .preview_key(draft, inputs.presets, PresetBrowseKey::Submit)
                                    .err();
                            }
                            Ok(ReplacementAction::NoopSamePreset)
                            | Ok(ReplacementAction::Confirm) => {}
                            Err(error) => self.error = Some(error),
                        }
                    }
                    let mut preset_row_focused = false;
                    let title = draft.name();
                    let picker = egui::ComboBox::from_id_salt(("preset picker", picker_query))
                        .width(picker_width)
                        .height(240.)
                        .selected_text(title)
                        .show_ui(ui, |ui| {
                            if let Some(view) = &browser_view {
                                for item in &view.items {
                                    match item {
                                        FactoryBrowserItem::Group(group) => {
                                            describe(
                                                ui.colored_label(
                                                    theme::TEXT_DIM,
                                                    RichText::new(&group.title).small().strong(),
                                                ),
                                                &group.accessibility_label,
                                                "Factory preset hierarchy group.",
                                            );
                                        }
                                        FactoryBrowserItem::Row(row) => {
                                            let row_text = preset_row_text(
                                                &row.name,
                                                row.metadata_summary.as_deref(),
                                            );
                                            let choice = describe(
                                                ui.selectable_label(row.selected, row_text),
                                                &row.accessibility_label,
                                                &row.accessibility_help,
                                            );
                                            preset_row_focused |= choice.has_focus();
                                            if self.replacement_restore_focus == Some(choice.id) {
                                                ui.ctx().memory_mut(|memory| {
                                                    memory.request_focus(choice.id);
                                                });
                                                self.replacement_restore_focus = None;
                                            }
                                            if row.cursor {
                                                if scrolled_cursor != Some(row.match_index) {
                                                    ui.ctx().memory_mut(|memory| {
                                                        memory.request_focus(choice.id);
                                                    });
                                                    choice.scroll_to_me(Some(egui::Align::Center));
                                                    scrolled_cursor = Some(row.match_index);
                                                }
                                                ui.painter().rect_stroke(
                                                    choice.rect.expand2(vec2(2., 1.)),
                                                    3.,
                                                    Stroke::new(1., AQUA.gamma_multiply(0.65)),
                                                    egui::StrokeKind::Inside,
                                                );
                                            }
                                            if choice.clicked() {
                                                match self.activate_preset_match(
                                                    draft,
                                                    inputs.presets,
                                                    row.match_index,
                                                    &row.name,
                                                    Some(choice.id),
                                                ) {
                                                    Ok(true) => egui::Popup::close_id(
                                                        ui.ctx(),
                                                        picker_id.with("popup"),
                                                    ),
                                                    Ok(false) => {
                                                        if self
                                                            .replacement_confirmation
                                                            .pending_view()
                                                            .is_some()
                                                        {
                                                            egui::Popup::close_id(
                                                                ui.ctx(),
                                                                picker_id.with("popup"),
                                                            );
                                                        }
                                                    }
                                                    Err(error) => self.error = Some(error),
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        })
                        .response;
                    self.browser_scrolled_cursor = if picker_open { scrolled_cursor } else { None };
                    let picker_focused = picker.has_focus();
                    let focused_outside_scope = ui
                        .ctx()
                        .memory(|memory| memory.focused())
                        .is_some()
                        && !search_is_focused
                        && !picker_focused
                        && !preset_row_focused;
                    if picker_open {
                        if !self.preset_picker_was_open
                            || search_is_focused
                            || picker_focused
                            || preset_row_focused
                        {
                            self.preset_keyboard_scope = true;
                        } else if focused_outside_scope {
                            self.preset_keyboard_scope = false;
                        }
                    } else {
                        self.preset_keyboard_scope = false;
                    }
                    self.preset_picker_was_open = picker_open;
                    describe(
                        picker,
                        "Choose preset",
                        "Replace the local draft with a preset.",
                    );
                    if let Some(factory) = rizz_dsp::forge::presets::find(draft.name()) {
                        let mut filter_query = None;
                        for (field, value) in [
                            ("bank", factory.bank),
                            ("genre", factory.genre),
                            ("character", factory.character),
                        ] {
                            ui.push_id(field, |ui| {
                                let button = describe(
                                    ui.small_button(value),
                                    &format!("Filter presets: {value}"),
                                    &format!(
                                        "Search with scoped metadata terms for presets sharing this factory {field}: {value}. Keyboard browsing remains available in the search field."
                                    ),
                                );
                                if button.clicked() {
                                    filter_query = Some(scoped_factory_metadata_query(field, value));
                                }
                            });
                        }
                        if let Some(query) = filter_query {
                            self.browser.set_query(query);
                            ui.ctx().memory_mut(|memory| memory.request_focus(search_id));
                        }
                    }
                }
                if let Some(view) = &browser_view {
                    describe(
                        ui.colored_label(theme::TEXT_DIM, &view.status_text),
                        "Preset browser status",
                        &view.status_accessibility,
                    );
                }
                replacement_confirmation_context = Some((picker_id, escape_pressed));
                if self.custom_preset_capture {
                    ui.separator();
                    ui.end_row();
                    ui.horizontal(|ui| {
                        ui.label("Save as");
                        let name_edit = egui::TextEdit::singleline(&mut self.save_name)
                            .desired_width(if narrow { 104. } else { 148. })
                            .hint_text("Custom preset");
                        let name_response = ui.add(name_edit);
                        describe(
                            name_response,
                            "Custom preset name",
                            "Capture the current local draft as a new custom preset candidate. Names are trimmed, limited to 64 characters, cannot contain line breaks, and cannot replace factory or existing library presets.",
                        );
                        let validation = new_custom_preset_name(&self.save_name, inputs.presets);
                        let save_help = match &validation {
                            Ok(name) => format!(
                                "Capture the current local draft as custom preset {name}. The host owns library persistence and document publication."
                            ),
                            Err(error) => error.clone(),
                        };
                        let save = describe(
                            ui.add_enabled(validation.is_ok(), egui::Button::new("Save preset")),
                            "Save custom preset",
                            &save_help,
                        );
                        if save.clicked()
                            && let Ok(ref name) = validation
                        {
                            match custom_preset_from_draft(
                                name,
                                draft,
                                draft.mappings(inputs.mappings),
                                inputs.presets,
                            ) {
                                Ok(preset) => {
                                    self.save_preset_request = Some(preset);
                                    self.error = None;
                                }
                                Err(error) => self.error = Some(error),
                            }
                        }
                    });
                    let validation = new_custom_preset_name(&self.save_name, inputs.presets);
                    if !self.save_name.trim().is_empty()
                        && let Err(error) = validation
                    {
                        ui.colored_label(theme::WARNING, error);
                    }
                }
            });
            if let Some((picker_id, escape_pressed)) = replacement_confirmation_context {
                self.show_replacement_confirmation(ui, draft, Some(picker_id), escape_pressed);
            }
        });
        self.instrument_overview(ui, draft, inputs.waveform);
        let macros = draft.mappings(inputs.mappings).to_vec();
        if ui.available_width() >= 1100. {
            ui.columns(3, |cols| {
                self.output_peak_section(&mut cols[0]);
                if !macros.is_empty() {
                    self.performance_card(&mut cols[0], draft, &macros);
                }
                self.macro_matrix_card(&mut cols[1], draft);
                self.modulation_overview_card(&mut cols[2], draft);
            });
        } else {
            self.output_peak_section(ui);
            if !macros.is_empty() {
                self.performance_card(ui, draft, &macros);
            }
            self.macro_matrix_card(ui, draft);
            self.modulation_overview_card(ui, draft);
        }
    }

    fn playable_page(&mut self, ui: &mut Ui, draft: &mut Draft) {
        if self.keybed_enabled {
            self.keybed_card(ui);
        } else {
            self.keybed_host_blur();
        }
        if self.audition_touch_enabled {
            self.audition_touch_card(ui);
        } else {
            self.audition_host_blur();
        }
        card(ui, "PLAYABLE CONTROLS", |ui| {
            if let Some(id) = self.pending_playable_focus.take() {
                ui.ctx().memory_mut(|memory| memory.request_focus(id));
            }
            let first_key = forge_control::ROTARY_HOST_BACKED_KEYS[0];
            let last_key = forge_control::ROTARY_HOST_BACKED_KEYS
                [forge_control::ROTARY_HOST_BACKED_KEYS.len() - 1];
            let first_id = ui.data_mut(|data| {
                data.get_persisted::<egui::Id>(egui::Id::unique((
                    "forge-playable-rotary-id",
                    first_key,
                )))
            });
            let last_id = ui.data_mut(|data| {
                data.get_persisted::<egui::Id>(egui::Id::unique((
                    "forge-playable-rotary-id",
                    last_key,
                )))
            });
            let rotary_ids: Vec<(&'static str, egui::Id)> = forge_control::ROTARY_HOST_BACKED_KEYS
                .iter()
                .filter_map(|key| {
                    ui.data_mut(|data| {
                        data.get_persisted::<egui::Id>(egui::Id::unique((
                            "forge-playable-rotary-id",
                            key,
                        )))
                    })
                    .map(|id| (*key, id))
                })
                .collect();
            if ui.input(|input| input.key_pressed(egui::Key::Escape))
                && let Some((key, id)) = ui
                    .ctx()
                    .memory(|memory| memory.focused())
                    .and_then(|focused| rotary_ids.iter().find(|(_, id)| *id == focused).copied())
                && !self.rotary_transactions.contains_key(key)
            {
                ui.ctx().memory_mut(|memory| memory.surrender_focus(id));
            }
            let focus_at_start = ui.ctx().memory(|memory| memory.focused());
            let tab_direction = playable_tab_direction(ui);
            let wraps_forward = tab_direction > 0 && last_id.is_some() && focus_at_start == last_id;
            let wraps_reverse =
                tab_direction < 0 && first_id.is_some() && focus_at_start == first_id;
            if wraps_forward || wraps_reverse {
                ui.ctx()
                    .memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
            }
            let surface = forge_control::rotary_playable_flow_layout_auto(
                ui.available_width(),
                ui.clip_rect().height(),
            );
            let Ok(surface) = surface else {
                ui.colored_label(theme::WARNING, "Unavailable playable-control layout");
                return;
            };
            let (outer, _) = ui.allocate_exact_size(
                vec2(surface.required_width, surface.required_height),
                egui::Sense::hover(),
            );
            for control in &surface.controls {
                let logical = control.bounds;
                let rect = egui::Rect::from_min_size(
                    outer.min + vec2(logical.x, logical.y),
                    vec2(logical.width, logical.height),
                );
                let caption =
                    forge_control::rotary_control_caption(control.key).unwrap_or(control.key);
                let mut control_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .id_salt(("playable-control", control.key)),
                );
                self.mapped_control_sized(
                    &mut control_ui,
                    draft,
                    control.key,
                    caption,
                    None,
                    Some(logical.width),
                );
                ui.painter().text(
                    pos2(
                        outer.min.x + control.section_position.x,
                        outer.min.y + control.section_position.y,
                    ),
                    Align2::CENTER_CENTER,
                    control.section_caption.to_ascii_uppercase(),
                    theme::medium(9.),
                    theme::TEXT_DIM,
                );
            }
            if let (Some(first_id), Some(last_id)) = (first_id, last_id) {
                if wraps_forward {
                    self.pending_playable_focus = Some(first_id);
                } else if wraps_reverse {
                    self.pending_playable_focus = Some(last_id);
                }
            }
            ui.horizontal_wrapped(|ui| {
                for key in forge_control::ROTARY_HOST_BACKED_KEYS {
                    destination_feedback(ui, draft, key);
                }
            });
        });
    }

    fn keybed_control_frame(
        ui: &mut Ui,
        outer: egui::Rect,
        control: &KeybedControlView,
    ) -> (egui::Rect, egui::Ui) {
        let logical = control.bounds;
        let rect = egui::Rect::from_min_size(
            outer.min + vec2(logical.x, logical.y),
            vec2(logical.width, logical.height),
        );
        let control_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .id_salt(("forge-keybed-control", control.focus_order)),
        );
        let mut control_ui = control_ui;
        control_ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        control_ui.spacing_mut().item_spacing.y = 1.;
        (rect, control_ui)
    }

    fn keybed_control_widget_size(control: &KeybedControlView) -> egui::Vec2 {
        vec2(control.bounds.width, (control.bounds.height - 16.).max(18.))
    }

    fn keybed_pointer_button(button: egui::PointerButton) -> KeybedPointerButton {
        match button {
            egui::PointerButton::Primary => KeybedPointerButton::Primary,
            egui::PointerButton::Secondary => KeybedPointerButton::Secondary,
            egui::PointerButton::Middle => KeybedPointerButton::Middle,
            egui::PointerButton::Extra1 => KeybedPointerButton::Back,
            egui::PointerButton::Extra2 => KeybedPointerButton::Extra,
        }
    }

    fn keybed_physical_key(key: egui::Key) -> Option<KeybedPhysicalKey> {
        match key {
            egui::Key::A => Some(KeybedPhysicalKey::A),
            egui::Key::W => Some(KeybedPhysicalKey::W),
            egui::Key::S => Some(KeybedPhysicalKey::S),
            egui::Key::E => Some(KeybedPhysicalKey::E),
            egui::Key::D => Some(KeybedPhysicalKey::D),
            egui::Key::F => Some(KeybedPhysicalKey::F),
            egui::Key::T => Some(KeybedPhysicalKey::T),
            egui::Key::G => Some(KeybedPhysicalKey::G),
            egui::Key::Y => Some(KeybedPhysicalKey::Y),
            egui::Key::H => Some(KeybedPhysicalKey::H),
            egui::Key::U => Some(KeybedPhysicalKey::U),
            egui::Key::J => Some(KeybedPhysicalKey::J),
            egui::Key::K => Some(KeybedPhysicalKey::K),
            egui::Key::O => Some(KeybedPhysicalKey::O),
            egui::Key::L => Some(KeybedPhysicalKey::L),
            egui::Key::P => Some(KeybedPhysicalKey::P),
            egui::Key::Semicolon => Some(KeybedPhysicalKey::Semicolon),
            _ => None,
        }
    }

    fn keybed_key_at(frame: &KeybedFrame, outer: egui::Rect, pos: egui::Pos2) -> Option<u8> {
        let local = forge_control::LogicalPoint::new(pos.x - outer.min.x, pos.y - outer.min.y);
        keybed_hit_key(frame, local).map(|hit| hit.key)
    }

    fn process_keybed_input(&mut self, ui: &Ui, outer: egui::Rect, frame: &KeybedFrame) {
        const MOUSE_POINTER: u64 = 0;
        let events = ui.input(|input| input.events.clone());
        // egui reports primary touch additionally as ordinary pointer input.
        // Suppress only primary pointer positions mirrored by an explicit
        // touch event in this frame, so one finger cannot open both the mouse
        // owner and its multi-pointer owner while an independent mouse can
        // still press/release elsewhere in the same frame.
        let touch_positions: Vec<egui::Pos2> = events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Touch { pos, .. } => Some(*pos),
                _ => None,
            })
            .collect();
        let mirrored_touch = |pos: egui::Pos2| {
            touch_positions
                .iter()
                .any(|touch| (touch.x - pos.x).abs() <= 0.01 && (touch.y - pos.y).abs() <= 0.01)
        };
        // egui-winit can mirror touch end as PointerGone. That mirrored loss
        // must not cancel an independent mouse hold; a terminal touch already
        // retires its own exact owner.
        let terminal_touch = events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Touch {
                    phase: egui::TouchPhase::End | egui::TouchPhase::Cancel,
                    ..
                }
            )
        });
        let window_focused = ui.input(|input| input.focused);
        let text_editing = ui.ctx().text_edit_focused();
        let visible_clip = ui.clip_rect();
        let visible_position = |pos: egui::Pos2| visible_clip.contains(pos);
        let mut primary_down = ui.input(|input| input.pointer.primary_down());
        for event in events.iter().rev() {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } = event
                && !mirrored_touch(*pos)
            {
                primary_down = !pressed;
            }
        }
        if !window_focused {
            self.keybed_host_blur();
            return;
        }
        for event in events {
            match event {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    let button = Self::keybed_pointer_button(button);
                    if button == KeybedPointerButton::Primary && mirrored_touch(pos) {
                        continue;
                    }
                    if pressed {
                        if visible_position(pos)
                            && let Some(key) = Self::keybed_key_at(frame, outer, pos)
                        {
                            match self.keybed.pointer_down(MOUSE_POINTER, key, button) {
                                Ok(intents) => self.queue_keybed_intents(intents),
                                Err(error) => self.error = Some(error),
                            }
                        }
                    } else {
                        let intents = self.keybed.pointer_up(MOUSE_POINTER, button);
                        self.queue_keybed_intents(intents);
                    }
                    if button == KeybedPointerButton::Primary {
                        primary_down = pressed;
                    }
                }
                egui::Event::PointerMoved(pos) if primary_down && !mirrored_touch(pos) => {
                    if visible_position(pos)
                        && let Some(key) = Self::keybed_key_at(frame, outer, pos)
                    {
                        match self.keybed.pointer_move(MOUSE_POINTER, key) {
                            Ok(intents) => self.queue_keybed_intents(intents),
                            Err(error) => self.error = Some(error),
                        }
                    }
                }
                egui::Event::PointerGone if !terminal_touch => {
                    let intents = self.keybed.pointer_cancel(MOUSE_POINTER);
                    self.queue_keybed_intents(intents);
                }
                egui::Event::Touch {
                    device_id,
                    id,
                    phase,
                    pos,
                    ..
                } => match phase {
                    egui::TouchPhase::Start => {
                        let pointer = self.keybed_touch_owner(device_id, id);
                        if visible_position(pos)
                            && let Some(key) = Self::keybed_key_at(frame, outer, pos)
                        {
                            match self.keybed.pointer_down(
                                pointer,
                                key,
                                KeybedPointerButton::Primary,
                            ) {
                                Ok(intents) => self.queue_keybed_intents(intents),
                                Err(error) => self.error = Some(error),
                            }
                        }
                    }
                    egui::TouchPhase::Move => {
                        let Some(pointer) =
                            self.keybed_touch_owners.get(&(device_id.0, id.0)).copied()
                        else {
                            continue;
                        };
                        if visible_position(pos)
                            && let Some(key) = Self::keybed_key_at(frame, outer, pos)
                        {
                            match self.keybed.pointer_move(pointer, key) {
                                Ok(intents) => self.queue_keybed_intents(intents),
                                Err(error) => self.error = Some(error),
                            }
                        }
                    }
                    egui::TouchPhase::End => {
                        if let Some(pointer) =
                            self.keybed_touch_owners.get(&(device_id.0, id.0)).copied()
                        {
                            let intents = self
                                .keybed
                                .pointer_up(pointer, KeybedPointerButton::Primary);
                            self.queue_keybed_intents(intents);
                        }
                        self.release_keybed_touch_owner(device_id, id);
                    }
                    egui::TouchPhase::Cancel => {
                        if let Some(pointer) =
                            self.keybed_touch_owners.get(&(device_id.0, id.0)).copied()
                        {
                            let intents = self.keybed.pointer_cancel(pointer);
                            self.queue_keybed_intents(intents);
                        }
                        self.release_keybed_touch_owner(device_id, id);
                    }
                },
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    if pressed && (modifiers.command || modifiers.ctrl || modifiers.alt) {
                        continue;
                    }
                    if pressed && (repeat || text_editing) {
                        continue;
                    }
                    let performance_key = physical_key.unwrap_or(key);
                    if performance_key == egui::Key::Space {
                        if !pressed && self.keybed_space_pedal {
                            self.keybed_space_pedal = false;
                            let intents = self.keybed.set_pedal(false);
                            self.queue_keybed_intents(intents);
                            continue;
                        }
                        if self.keybed_pedal_focused {
                            // Focused-button activation owns Space. Let egui
                            // deliver the activation click instead of making
                            // the key dead or racing a momentary pedal edge.
                            continue;
                        }
                        if pressed && !self.keybed.pedal() {
                            self.keybed_space_pedal = true;
                            let intents = self.keybed.set_pedal(true);
                            self.queue_keybed_intents(intents);
                        }
                        continue;
                    }
                    if let Some(physical) = Self::keybed_physical_key(performance_key) {
                        if pressed {
                            match self.keybed.press_physical(physical) {
                                Ok(intents) => self.queue_keybed_intents(intents),
                                Err(error) => self.error = Some(error),
                            }
                        } else {
                            let intents = self.keybed.release_physical(physical);
                            self.queue_keybed_intents(intents);
                        }
                        continue;
                    }
                    if pressed {
                        // Performance keys share one positional layout. Using
                        // logical letters here would make AZERTY Z collide
                        // with the physical-W piano key.
                        match performance_key {
                            egui::Key::Z => {
                                self.keybed.octave_down();
                            }
                            egui::Key::X => {
                                self.keybed.octave_up();
                            }
                            egui::Key::C => {
                                self.keybed.step_velocity(-1);
                            }
                            egui::Key::V => {
                                self.keybed.step_velocity(1);
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn keybed_accessibility_tap(&mut self, key: u8) {
        // Zero is the mouse owner and high-bit owners are touch contacts in
        // this reference host. Owner one is reserved for complete assistive
        // technology taps, which have no meaningful hold duration.
        const ACCESSIBILITY_OWNER: u64 = 1;
        match self
            .keybed
            .press(KeybedOwner::Pointer(ACCESSIBILITY_OWNER), key)
        {
            Ok(mut intents) => {
                if matches!(intents.first(), Some(KeybedIntent::NoteOn { .. })) {
                    let release = self
                        .keybed
                        .pointer_up(ACCESSIBILITY_OWNER, KeybedPointerButton::Primary);
                    intents.extend(release);
                }
                self.queue_keybed_intents(intents);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn paint_keybed_key(ui: &mut Ui, outer: egui::Rect, key: &KeybedKeyView) -> Option<u8> {
        let rect = egui::Rect::from_min_size(
            outer.min + vec2(key.bounds.x, key.bounds.y),
            vec2(key.bounds.width, key.bounds.height),
        );
        let mut sense = egui::Sense::click_and_drag();
        sense -= egui::Sense::FOCUSABLE;
        let response = ui.allocate_rect(rect, sense);
        let response = describe(response, &key.accessibility_label, &key.accessibility_help);
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_role(egui::accesskit::Role::Button);
            node.set_bounds(egui::accesskit::Rect {
                x0: rect.min.x.into(),
                y0: rect.min.y.into(),
                x1: rect.max.x.into(),
                y1: rect.max.y.into(),
            });
            node.add_action(egui::accesskit::Action::Click);
        });
        let accesskit_click = ui.input(|input| {
            input.has_accesskit_action_request(response.id, egui::accesskit::Action::Click)
        });
        let fill = keybed_state_fill(key.black, key.active_held_count > 0, key.sustained);
        let stroke = if key.black {
            theme::BG
        } else {
            Color32::from_rgb(0x5D, 0x66, 0x75)
        };
        ui.painter().rect(
            rect.shrink(0.5),
            if key.black { 2. } else { 1. },
            fill,
            Stroke::new(1., stroke),
            egui::StrokeKind::Inside,
        );
        if !key.black && key.key.is_multiple_of(12) {
            ui.painter().text(
                pos2(rect.center().x, rect.bottom() - 9.),
                Align2::CENTER_CENTER,
                &key.note_name,
                theme::medium(9.),
                theme::BG,
            );
        }
        let marker_color = keybed_overlay_color(fill);
        for marker in &key.markers {
            let marker_rect = egui::Rect::from_min_size(
                outer.min + vec2(marker.bounds.x, marker.bounds.y),
                vec2(marker.bounds.width, marker.bounds.height),
            );
            match marker.kind {
                KeybedKeyMarker::PhysicalPress => {
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![
                            pos2(marker_rect.left(), marker_rect.top()),
                            pos2(marker_rect.right(), marker_rect.top()),
                            pos2(marker_rect.center().x, marker_rect.bottom()),
                        ],
                        marker_color,
                        Stroke::NONE,
                    ));
                }
                KeybedKeyMarker::Latch => {
                    ui.painter().line_segment(
                        [
                            pos2(marker_rect.left(), marker_rect.center().y),
                            pos2(marker_rect.right(), marker_rect.center().y),
                        ],
                        Stroke::new(marker_rect.height().max(1.5), marker_color),
                    );
                }
            }
        }
        if key.held_count > 1 {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                key.held_count.to_string(),
                theme::medium(9.),
                keybed_overlay_color(fill),
            );
        }
        accesskit_click.then_some(key.key)
    }

    fn keybed_card(&mut self, ui: &mut Ui) {
        card(ui, "KEYBED", |ui| {
            ui.colored_label(
                theme::TEXT_DIM,
                "Primary-touch and multi-touch piano input · physical A W S E D F T G Y H U J K O L P ; keys · Z/X octave · C/V velocity · hosts route intents to real Forge voices",
            );
            let host_width = ui.available_width();
            let width = host_width.max(crate::vm::forge::keybed::KEYBED_MINIMUM_WIDTH);
            let Ok(required_height) = keybed_required_height(width, self.keybed.octave()) else {
                ui.colored_label(theme::WARNING, "Unavailable keybed layout");
                return;
            };
            let Ok(frame) = keybed_frame(width, required_height, self.keybed.octave()) else {
                ui.colored_label(theme::WARNING, "Unavailable keybed geometry");
                return;
            };
            let render = |ui: &mut Ui, editor: &mut Self| {
                let (outer, _) = ui
                    .allocate_exact_size(vec2(width, frame.required_height), egui::Sense::hover());
                editor.process_keybed_input(ui, outer, &frame);
                let Ok(view) = keybed_view(&editor.keybed, width, frame.required_height) else {
                    ui.colored_label(theme::WARNING, "Unavailable keybed view");
                    return;
                };
                let controls = [
                    view.octave_control.clone(),
                    view.velocity_control.clone(),
                    view.pedal_control.clone(),
                ];
                for control in &controls {
                    let (_rect, mut control_ui) = Self::keybed_control_frame(ui, outer, control);
                    control_ui.label(
                        RichText::new(format!("{} · {}", control.label, control.value_text))
                            .font(theme::medium(9.))
                            .color(theme::TEXT_DIM),
                    );
                    match control.kind {
                        KeybedControlKind::Octave => {
                            let mut octave = i32::from(editor.keybed.octave());
                            let response = describe(
                                control_ui.add_sized(
                                    Self::keybed_control_widget_size(control),
                                    egui::DragValue::new(&mut octave)
                                        .range(
                                            i32::from(crate::vm::forge::keybed::KEYBED_MIN_OCTAVE)
                                                ..=i32::from(
                                                    crate::vm::forge::keybed::KEYBED_MAX_OCTAVE,
                                                ),
                                        )
                                        .speed(0.04),
                                ),
                                &control.accessibility_label,
                                &control.accessibility_help,
                            );
                            if response.changed()
                                && let Err(error) = editor.keybed.select_octave(octave as i8)
                            {
                                editor.error = Some(error);
                            }
                        }
                        KeybedControlKind::Velocity => {
                            let mut velocity = i32::from(editor.keybed.velocity());
                            let response = describe(
                                control_ui.add_sized(
                                    Self::keybed_control_widget_size(control),
                                    egui::DragValue::new(&mut velocity)
                                        .range(1..=127)
                                        .speed(0.3),
                                ),
                                &control.accessibility_label,
                                &control.accessibility_help,
                            );
                            if response.changed()
                                && let Err(error) = editor.keybed.select_velocity(velocity as u8)
                            {
                                editor.error = Some(error);
                            }
                        }
                        KeybedControlKind::Pedal => {
                            let response = describe(
                                control_ui.add_sized(
                                    Self::keybed_control_widget_size(control),
                                    egui::Button::new(
                                        RichText::new(&control.value_text)
                                            .font(theme::medium(10.))
                                            .color(if control.active {
                                                theme::WARNING
                                            } else {
                                                theme::TEXT_DIM
                                            }),
                                    )
                                    .selected(control.active),
                                ),
                                &control.accessibility_label,
                                &control.accessibility_help,
                            );
                            editor.keybed_pedal_focused =
                                response.ctx.memory(|memory| memory.has_focus(response.id));
                            let (fresh_activation, repeated_activation, accesskit_clicked) =
                                control_ui.input(|input| {
                                    let mut fresh = false;
                                    let mut repeated = false;
                                    for event in &input.events {
                                        if let egui::Event::Key {
                                            key: egui::Key::Space | egui::Key::Enter,
                                            pressed: true,
                                            repeat,
                                            ..
                                        } = event
                                        {
                                            if *repeat {
                                                repeated = true;
                                            } else {
                                                fresh = true;
                                            }
                                        }
                                    }
                                    (
                                        fresh,
                                        repeated,
                                        input.has_accesskit_action_request(
                                            response.id,
                                            egui::accesskit::Action::Click,
                                        ),
                                    )
                                });
                            let pointer_clicked = response.clicked_by(egui::PointerButton::Primary);
                            let keyboard_clicked =
                                response.clicked() && !pointer_clicked && !accesskit_clicked;
                            if pointer_clicked
                                || accesskit_clicked
                                || (keyboard_clicked && (fresh_activation || !repeated_activation))
                            {
                                let intents = editor.keybed.set_pedal(!editor.keybed.pedal());
                                editor.queue_keybed_intents(intents);
                            }
                        }
                    }
                }
                for key in &view.white_keys {
                    if let Some(note) = Self::paint_keybed_key(ui, outer, key) {
                        editor.keybed_accessibility_tap(note);
                    }
                }
                for key in &view.black_keys {
                    if let Some(note) = Self::paint_keybed_key(ui, outer, key) {
                        editor.keybed_accessibility_tap(note);
                    }
                }
                let status = view.frame.status_bounds;
                let status_rect = egui::Rect::from_min_size(
                    outer.min + vec2(status.x, status.y),
                    vec2(status.width, status.height),
                );
                ui.put(
                    status_rect,
                    egui::Label::new(
                        RichText::new(&view.status_text)
                            .font(theme::body(10.))
                            .color(if view.held_count > 0 {
                                AQUA
                            } else {
                                theme::TEXT_DIM
                            }),
                    )
                    .selectable(false),
                )
                .on_hover_text(&view.accessibility_status);
            };
            if host_width < crate::vm::forge::keybed::KEYBED_MINIMUM_WIDTH {
                egui::ScrollArea::horizontal()
                    .id_salt("forge-keybed")
                    .auto_shrink([false, false])
                    .show(ui, |ui| render(ui, self));
            } else {
                render(ui, self);
            }
        });
    }

    fn audition_control_frame(
        ui: &mut Ui,
        outer: egui::Rect,
        control: &AuditionControlView,
    ) -> (egui::Rect, egui::Ui) {
        let logical = control.bounds;
        let rect = egui::Rect::from_min_size(
            outer.min + vec2(logical.x, logical.y),
            vec2(logical.width, logical.height),
        );
        let control_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .id_salt(("forge-audition-control", control.focus_order)),
        );
        (rect, control_ui)
    }

    fn audition_touch_card(&mut self, ui: &mut Ui) {
        card(ui, "TOUCH / AUDITION", |ui| {
            ui.colored_label(
                theme::TEXT_DIM,
                "Host audition intent surface · production hosts route these events to the real Forge voice engine",
            );
            let width = ui.available_width();
            let Ok(required_height) = audition_touch_required_height(width) else {
                ui.colored_label(theme::WARNING, "Unavailable audition-touch layout");
                return;
            };
            let Ok(view) = audition_touch_view(&self.audition_touch, width, required_height) else {
                ui.colored_label(theme::WARNING, "Unavailable audition-touch view");
                return;
            };
            let controls = [
                view.key_control.clone(),
                view.velocity_control.clone(),
                view.soft_control.clone(),
                view.hard_control.clone(),
                view.hold_control.clone(),
                view.compare_control.clone(),
            ];
            let (outer, _) = ui.allocate_exact_size(
                vec2(width, view.frame.required_height),
                egui::Sense::hover(),
            );
            for control in &controls {
                let (_rect, mut control_ui) = Self::audition_control_frame(ui, outer, control);
                match control.kind {
                    AuditionControlKind::Key => {
                        control_ui.label(
                            RichText::new(format!("{} · {}", control.label, control.value_text))
                                .font(theme::medium(9.))
                                .color(theme::TEXT_DIM),
                        );
                        let mut key = i32::from(self.audition_touch.key());
                        let response = describe(
                            control_ui.add_sized(
                                control_ui.available_size(),
                                egui::DragValue::new(&mut key).range(0..=127).speed(0.2),
                            ),
                            &control.accessibility_label,
                            &control.accessibility_help,
                        );
                        if response.changed()
                            && let Err(error) = self.audition_touch.select_key(key as u8)
                        {
                            self.error = Some(error);
                        }
                    }
                    AuditionControlKind::Velocity => {
                        control_ui.label(
                            RichText::new(format!("{} · {}", control.label, control.value_text))
                                .font(theme::medium(9.))
                                .color(theme::TEXT_DIM),
                        );
                        let mut velocity = i32::from(self.audition_touch.velocity());
                        let response = describe(
                            control_ui.add_sized(
                                control_ui.available_size(),
                                egui::DragValue::new(&mut velocity)
                                    .range(1..=127)
                                    .speed(0.3),
                            ),
                            &control.accessibility_label,
                            &control.accessibility_help,
                        );
                        if response.changed()
                            && let Err(error) = self.audition_touch.select_velocity(velocity as u8)
                        {
                            self.error = Some(error);
                        }
                    }
                    AuditionControlKind::Soft | AuditionControlKind::Hard => {
                        let text = format!("{} · {}", control.label, control.value_text);
                        let mut button = egui::Button::new(text);
                        if control.selected {
                            button = button.fill(AQUA.gamma_multiply(0.22));
                        }
                        let response = describe(
                            control_ui.add_sized(control_ui.available_size(), button),
                            &control.accessibility_label,
                            &control.accessibility_help,
                        );
                        if response.clicked() {
                            if control.kind == AuditionControlKind::Soft {
                                self.audition_touch.select_soft_velocity();
                            } else {
                                self.audition_touch.select_hard_velocity();
                            }
                        }
                    }
                    AuditionControlKind::Hold => {
                        let active = self.audition_touch.held_count() > 0;
                        let text = if active {
                            format!("{}\nheld · release or blur", control.label)
                        } else {
                            format!("{}\n{}", control.label, control.value_text)
                        };
                        let mut button = egui::Button::new(text);
                        if active {
                            button = button.fill(LILAC.gamma_multiply(0.2));
                        }
                        let response = describe(
                            control_ui.add_sized(control_ui.available_size(), button),
                            &control.accessibility_label,
                            &control.accessibility_help,
                        );
                        let id = control_ui.scope_id();
                        let down = response.is_pointer_button_down_on();
                        let (primary_down, primary_pressed, touch_cancelled) =
                            response.ctx.input(|input| {
                                let primary_pressed = input.events.iter().any(|event| {
                                    matches!(
                                        event,
                                        egui::Event::PointerButton {
                                            button: egui::PointerButton::Primary,
                                            pressed: true,
                                            ..
                                        }
                                    )
                                });
                                let touch_cancelled = input.events.iter().any(|event| {
                                    matches!(
                                        event,
                                        egui::Event::Touch {
                                            phase: egui::TouchPhase::Cancel,
                                            ..
                                        }
                                    )
                                });
                                (
                                    input.pointer.primary_down(),
                                    primary_pressed,
                                    touch_cancelled,
                                )
                            });
                        if primary_pressed || !primary_down {
                            self.audition_cancelled_pointer_ids.remove(&id);
                        }
                        if touch_cancelled {
                            self.audition_cancelled_pointer_ids.insert(id);
                        }
                        let mut pointer_released = false;
                        if down
                            && primary_down
                            && !self.audition_cancelled_pointer_ids.contains(&id)
                            && self.audition_latched_hold.is_none()
                            && !self.audition_pointer_holds.contains_key(&id)
                        {
                            let (token, intents) = self.audition_touch.press();
                            self.audition_pointer_holds.insert(id, token);
                            self.queue_audition_intents(intents);
                        }
                        // A click-only egui button stops being a potential click
                        // after movement or a long press, but the audition hold
                        // remains open until the physical primary button is up.
                        // Touch cancellation has no token in egui's pointer
                        // emulation, so it conservatively releases this hold
                        // rather than risking a stuck note.
                        if (!primary_down || touch_cancelled)
                            && let Some(token) = self.audition_pointer_holds.remove(&id)
                        {
                            pointer_released = true;
                            let intents = self.audition_touch.release(token);
                            self.queue_audition_intents(intents);
                        }
                        // A press+release batched into one frame is still a
                        // complete momentary touch, never a stuck latched note.
                        let pointer_clicked = response.clicked_by(egui::PointerButton::Primary);
                        let keyboard_activation = response.has_focus()
                            && response.ctx.input(|input| {
                                input.events.iter().any(|event| {
                                    matches!(
                                        event,
                                        egui::Event::Key {
                                            key: egui::Key::Space | egui::Key::Enter,
                                            pressed: true,
                                            repeat: false,
                                            ..
                                        }
                                    )
                                })
                            });
                        let accesskit_activation = response.ctx.input(|input| {
                            input.has_accesskit_action_request(
                                response.id,
                                egui::accesskit::Action::Click,
                            )
                        });
                        let non_pointer_activation = keyboard_activation || accesskit_activation;
                        if pointer_clicked && !pointer_released {
                            if let Some((_, token)) = self.audition_latched_hold.take() {
                                let intents = self.audition_touch.release(token);
                                self.queue_audition_intents(intents);
                            } else {
                                let (token, on) = self.audition_touch.press();
                                let off = self.audition_touch.release(token);
                                self.queue_audition_intents(on.into_iter().chain(off));
                            }
                        } else if response.clicked()
                            && non_pointer_activation
                            && !pointer_clicked
                            && !pointer_released
                        {
                            // Keyboard and assistive-technology activation toggles a
                            // sustained hold; key repeat never retriggers it.
                            let intents =
                                if let Some((_, token)) = self.audition_latched_hold.take() {
                                    self.audition_touch.release(token)
                                } else {
                                    let (token, intents) = self.audition_touch.press();
                                    self.audition_latched_hold = Some((id, token));
                                    intents
                                };
                            self.queue_audition_intents(intents);
                        }
                    }
                    AuditionControlKind::Compare => {
                        let text = format!("{}\n{}", control.label, control.value_text);
                        let response = describe(
                            control_ui
                                .add_sized(control_ui.available_size(), egui::Button::new(text)),
                            &control.accessibility_label,
                            &control.accessibility_help,
                        );
                        if response.clicked() {
                            self.queue_audition_intents([self.audition_touch.compare()]);
                        }
                    }
                }
            }
            let status = view.frame.status_bounds;
            let status_rect = egui::Rect::from_min_size(
                outer.min + vec2(status.x, status.y),
                vec2(status.width, status.height),
            );
            ui.painter().text(
                status_rect.left_center(),
                Align2::LEFT_CENTER,
                format!("{} · intents only; host owns playback", view.status_text),
                theme::medium(10.),
                if view.held_count > 0 {
                    LILAC
                } else {
                    theme::TEXT_DIM
                },
            );
        });
    }

    fn performance_card(&mut self, ui: &mut Ui, draft: &mut Draft, macros: &[Mapping]) {
        card(ui, "PERFORMANCE", |ui| {
            ui.horizontal_wrapped(|ui| {
                for m in macros {
                    if ui.available_size_before_wrap().x < 132. {
                        ui.end_row();
                    }
                    let view = performance_mapping_view(draft, m).ok();
                    ui.vertical(|ui| {
                        if view.as_ref().is_some_and(|view| view.enabled) {
                            self.mapped_control(ui, draft, &m.key, &m.label, Some(m));
                        } else {
                            ui.colored_label(theme::WARNING, &m.label);
                            ui.colored_label(theme::TEXT_DIM, "Unmapped");
                        }
                        if let Some(view) = view {
                            ui.set_max_width(126.);
                            let range_color = if view.outside_range {
                                theme::WARNING
                            } else {
                                theme::TEXT_DIM
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&view.range_text)
                                        .font(theme::body(10.))
                                        .color(range_color),
                                )
                                .wrap(),
                            )
                            .on_hover_text(&view.help);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{} · {:.2}→{:.2} norm",
                                        view.key, view.start_normalized, view.end_normalized
                                    ))
                                    .font(theme::body(10.))
                                    .color(range_color),
                                )
                                .wrap(),
                            )
                            .on_hover_text(&view.help);
                            if view.outside_range || view.state_text.contains("Rate pattern") {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&view.state_text)
                                            .font(theme::body(10.))
                                            .color(theme::WARNING),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(&view.help);
                            }
                        }
                    });
                }
            });
        });
    }

    fn macro_strip_surface(&mut self, ui: &mut Ui, draft: &mut Draft, width: f32) {
        let Ok(required_height) = macro_strip_required_height(width) else {
            ui.colored_label(theme::WARNING, "Unavailable performance macro layout");
            return;
        };
        let Ok(view) = macro_strip_view(draft, width, required_height) else {
            ui.colored_label(theme::WARNING, "Unavailable performance macro state");
            return;
        };
        let (outer, _) = ui.allocate_exact_size(vec2(width, required_height), egui::Sense::hover());
        for item in &view.items {
            let control_rect = egui::Rect::from_min_size(
                outer.min + vec2(item.bounds.x, item.bounds.y),
                vec2(item.bounds.width, item.bounds.height),
            );
            let mut control_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(control_rect)
                    .id_salt(("performance-macro", item.index)),
            );
            let mut active = self.rotary_transactions.remove(item.key.as_str());
            let outcome = scalar::rotary_control(
                &mut control_ui,
                draft,
                &item.key,
                item.bounds.width,
                &mut active,
            );
            if let Some(transaction) = active {
                self.rotary_transactions
                    .insert(item.key.clone(), transaction);
            }
            if let Some(outcome) = outcome {
                let clear_error = outcome.clear_error;
                let error = outcome.error.clone();
                let changed = outcome.canonical_change == ScalarChange::Changed;
                describe(
                    outcome.response,
                    &item.accessibility_label,
                    &item.accessibility_help,
                );
                if clear_error {
                    self.error = None;
                } else if error.is_some() {
                    self.error = error;
                } else if changed {
                    self.error = None;
                }
            }

            let detail_rect = egui::Rect::from_min_size(
                outer.min + vec2(item.detail_bounds.x, item.detail_bounds.y),
                vec2(item.detail_bounds.width, item.detail_bounds.height),
            );
            let painter = ui.painter_at(detail_rect);
            if item.unmapped {
                painter.text(
                    pos2(detail_rect.left(), detail_rect.top()),
                    Align2::LEFT_TOP,
                    "Unmapped",
                    theme::medium(9.5),
                    theme::WARNING.gamma_multiply(0.82),
                );
                painter.text(
                    pos2(detail_rect.left(), detail_rect.top() + 12.),
                    Align2::LEFT_TOP,
                    "no audible destination",
                    theme::body(9.5),
                    theme::TEXT_DIM,
                );
            } else {
                let mut lines: Vec<(String, Color32)> = item
                    .routes
                    .iter()
                    .map(|route| (route.compact_summary.clone(), LILAC))
                    .collect();
                lines.extend(
                    item.via_uses
                        .iter()
                        .map(|route| (route.summary.clone(), AQUA)),
                );
                let total = lines.len();
                for (row, (text, color)) in lines.into_iter().take(2).enumerate() {
                    painter.text(
                        pos2(detail_rect.left(), detail_rect.top() + row as f32 * 12.),
                        Align2::LEFT_TOP,
                        text,
                        theme::body(9.5),
                        color,
                    );
                }
                if total > 2 {
                    painter.text(
                        pos2(detail_rect.left(), detail_rect.top() + 24.),
                        Align2::LEFT_TOP,
                        format!("+{} more", total - 2),
                        theme::body(9.5),
                        theme::TEXT_DIM,
                    );
                }
            }
        }
    }

    fn macro_matrix_card(&mut self, ui: &mut Ui, draft: &mut Draft) {
        card(ui, "PERFORMANCE MACROS  /  MATRIX SOURCES", |ui| {
            let viewport_width = ui.available_width();
            // Use the canonical wrapping compact layout whenever the host
            // column can fit minimum-size targets. Only extremely narrow host
            // columns scroll horizontally rather than shrinking hit targets.
            let strip_width = viewport_width.max(280.);
            if viewport_width < 280. {
                egui::ScrollArea::horizontal()
                    .id_salt("forge-performance-macros")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.macro_strip_surface(ui, draft, strip_width);
                    });
            } else {
                self.macro_strip_surface(ui, draft, strip_width);
            }
            // Per-lane details are capped for density and painted geometry is
            // not semantic text. Keep the complete route feedback as real
            // visible/accessibility text; it also preserves the pre-strip
            // routing-summary behavior.
            let routed: Vec<String> = (1..=8)
                .filter_map(|i| {
                    let source = format!("macro{i}");
                    let rows = source_rows(draft, &source);
                    (!rows.is_empty()).then(|| format!("{source} → {}", rows.join(", ")))
                })
                .collect();
            if !routed.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(theme::TEXT_DIM, "Macro routing");
                    for row in routed {
                        ui.colored_label(LILAC, row);
                    }
                });
            }
        });
    }

    fn control(&mut self, ui: &mut Ui, draft: &mut Draft, key: &str, caption: &str) {
        self.mapped_control(ui, draft, key, caption, None);
    }

    fn control_sized(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        key: &str,
        caption: &str,
        diameter: f32,
    ) {
        self.mapped_control_sized(ui, draft, key, caption, None, Some(diameter));
    }

    fn mapped_control(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        key: &str,
        caption: &str,
        mapping: Option<&Mapping>,
    ) {
        self.mapped_control_sized(ui, draft, key, caption, mapping, None);
    }

    fn mapped_control_sized(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        key: &str,
        caption: &str,
        mapping: Option<&Mapping>,
        diameter_override: Option<f32>,
    ) {
        let Some(d) = V1::get(key) else {
            ui.colored_label(theme::WARNING, format!("Unavailable: {key}"));
            return;
        };
        let label = format!("{caption} · {}", d.key);
        // push_id creates a child UI, so the wrapping parent can't anticipate
        // the width of its contents. Break before opening the control scope.
        let diameter = diameter_override.unwrap_or(if mapping.is_some() { 64. } else { 68. });
        let needed = match d.taper {
            Taper::Linear | Taper::Log => {
                diameter.max(forge_control::ROTARY_CONTROL_MINIMUM_SIZE.width)
            }
            Taper::Choice(_) if !d.is_boolean() => 134.,
            _ => 0.,
        };
        if ui.available_size_before_wrap().x < needed {
            ui.end_row();
        }
        ui.push_id((key, caption), |ui| {
            let current = draft.value(key).unwrap_or_default();
            match d.taper {
                Taper::Linear | Taper::Log => {
                    if mapping.is_none() && production_rotary_control(key) {
                        let mut active = self.rotary_transactions.remove(key);
                        let outcome =
                            scalar::rotary_control(ui, draft, key, diameter, &mut active);
                        if let Some(transaction) = active {
                            self.rotary_transactions.insert(key.to_owned(), transaction);
                        }
                        if let Some(outcome) = outcome {
                            if outcome.clear_error {
                                self.error = None;
                            } else if outcome.error.is_some() {
                                self.error = outcome.error;
                            } else if outcome.canonical_change == ScalarChange::Changed {
                                self.error = None;
                            }
                        }
                        return;
                    }
                    let performance = mapping.filter(|m| m.performance_max().is_some());
                    let performance_max = performance.and_then(Mapping::performance_max);
                    let Some(control) = forge_control::ScalarControl::bind(draft, key) else {
                        ui.colored_label(theme::WARNING, format!("{caption}: no route"));
                        return;
                    };
                    // Knob travel is always the canonical normalized domain. Performance
                    // mappings use their documented narrower span; patch controls use the
                    // descriptor's full normalized wire domain, including log tapers.
                    let mut x = if let Some(max) = performance_max {
                        control.plain().unwrap_or_default() / f64::from(max)
                    } else {
                        control.normalized()
                    }
                    .clamp(0., 1.) as f32;
                    let default = if let Some(max) = performance_max {
                        (d.default / max).clamp(0., 1.)
                    } else {
                        forge_control::default_position(d) as f32
                    };
                    let unit = match d.unit {
                        "Hz" => ParamUnit::Hz,
                        "dB" => ParamUnit::Db,
                        "%" => ParamUnit::Percent,
                        _ => ParamUnit::None,
                    };
                    let modulation_travel = if mapping.is_none() {
                        draft.modulation_travel(key)
                    } else {
                        None
                    };
                    let response = ui.add(
                        Knob::new(&mut x, 0.0..=1.0, &label)
                            .caption(caption)
                            .diameter(diameter)
                            .default_value(default)
                            .step_size(control.normalized_step() as f32)
                            .unit(unit)
                            .bipolar(d.min < 0.)
                            .travel(modulation_travel.map(|travel| {
                                [travel.low as f32, travel.base as f32, travel.high as f32]
                            }))
                            .exact_entry_value(move |v| {
                                if let Some(max) = performance_max {
                                    f64::from(v) * f64::from(max)
                                } else {
                                    d.denormalize(f64::from(v)).unwrap_or_default()
                                }
                            })
                            .exact_parser(move |text| {
                                let wire = forge_control::parse(d, text).ok()?;
                                if let Some(max) = performance_max {
                                    wire.as_f64()
                                        .and_then(|wire| d.denormalize(wire))
                                        .map(|plain| plain / f64::from(max))
                                } else {
                                    forge_control::position(d, &wire)
                                }
                            })
                            .format(move |v| {
                                let wire = if let Some(max) = performance_max {
                                    let plain = f64::from(v) * f64::from(max);
                                    d.normalize(plain)
                                        .map(|x| forge_control::wire(d, x))
                                } else {
                                    Some(forge_control::wire(d, f64::from(v)))
                                };
                                wire.map_or_else(|| format!("{v:.2}"), |wire| {
                                    forge_control::readout(d, &wire)
                                })
                            }),
                    );
                    let mut detail = match (key, mapping.map(|m| m.label.as_str())) {
                        ("filter1.drive", Some("Grit")) => "Grit also sets the enabled Shaper if present. Unlink to keep only filter drive.".to_owned(),
                        ("filter1.drive", None) => "Editing Drive directly unlinks Grit from the Shaper.".to_owned(),
                        _ => String::new(),
                    };
                    if let Some(travel) = modulation_travel {
                        if !detail.is_empty() {
                            detail.push(' ');
                        }
                        detail.push_str(&format!(
                            "Potential modulation travel spans {:.0}%–{:.0}% of normalized control travel around a {:.0}% base; it is a static depth bound, not live playback.",
                            travel.low * 100.,
                            travel.high * 100.,
                            travel.base * 100.,
                        ));
                    }
                    if describe(response, &label, &registry_help(key, &detail)).changed() {
                        self.error = match performance {
                            Some(m) => {
                                let max = f64::from(m.performance_max().unwrap_or_default());
                                draft.performance(m, f64::from(x) * max)
                            }
                            None => control
                                .apply(draft, forge_control::Gesture::SetPosition(f64::from(x)))
                                .map(|_| ()),
                        }
                        .err();
                    }
                }
                Taper::Integer => {
                    if mapping.is_none() {
                        let height = diameter + 34.;
                        if let Some(outcome) =
                            scalar::integer_stepper(ui, draft, key, caption, diameter, height)
                            && outcome.error.is_some()
                        {
                            self.error = outcome.error;
                        }
                        return;
                    }
                    let mut n = current.as_u64().unwrap_or_default();
                    let width = diameter.max(forge_control::ROTARY_CONTROL_MINIMUM_SIZE.width);
                    let r = ui.add_sized(
                        [width, 24.],
                        egui::Slider::new(&mut n, d.min as u64..=d.max as u64).text(caption),
                    );
                    if describe(r, &label, d.help).changed() {
                        self.error = draft.set(key, json!(n)).err();
                    }
                }
                Taper::Choice(_) if d.is_boolean() => {
                    let mut on = current == true;
                    let r = ui.checkbox(&mut on, caption);
                    if describe(r, &label, d.help).changed() {
                        self.error = draft.set(key, json!(on)).err();
                    }
                }
                Taper::Choice(items) => {
                    let rate = mapping.is_some() && key == "lfo1.sync";
                    let items = if rate { WOBBLE_RATES } else { items };
                    let patterned = rate && draft.patch()["set"].get("lfo1.pattern").is_some();
                    ui.vertical(|ui| {
                        ui.colored_label(theme::TEXT_DIM, caption);
                        let r = egui::ComboBox::from_id_salt(key)
                            .width(if rate { 112. } else { 134. })
                            .selected_text(if patterned {
                                "Pattern"
                            } else {
                                current.as_str().unwrap_or("—")
                            })
                            .show_ui(ui, |ui| {
                                for &item in items {
                                    if ui.selectable_label(current == item, item).clicked() {
                                        self.error = if rate {
                                            draft.wobble_rate(item)
                                        } else {
                                            draft.set(key, json!(item))
                                        }
                                        .err();
                                    }
                                }
                            })
                            .response;
                        let detail = if patterned {
                            "Choosing a fixed division clears the current rate pattern."
                        } else {
                            ""
                        };
                        describe(r, &label, &registry_help(key, detail));
                    });
                }
            }
        });
    }
}

// Structural editors have no scalar descriptor of their own. Keep the
// associated registry help and add the local action's consequence.

fn preset_row_text(name: &str, summary: Option<&str>) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let name_format = egui::TextFormat {
        font_id: theme::body(14.),
        color: theme::TEXT,
        ..Default::default()
    };
    job.append(name, 0., name_format.clone());
    if let Some(summary) = summary {
        job.append("  ", 0., name_format);
        job.append(
            summary,
            0.,
            egui::TextFormat {
                font_id: theme::body(11.5),
                color: theme::TEXT_DIM,
                ..Default::default()
            },
        );
    }
    job
}

fn playable_tab_direction(ui: &Ui) -> isize {
    ui.input(|input| {
        input
            .raw
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key {
                    key: egui::Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none() => Some(1),
                egui::Event::Key {
                    key: egui::Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.shift_only() => Some(-1),
                _ => None,
            })
            .sum()
    })
}

fn preset_browse_key(ui: &Ui) -> isize {
    ui.input(|input| {
        input
            .raw
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key {
                    key: egui::Key::ArrowDown,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none() => Some(1),
                egui::Event::Key {
                    key: egui::Key::ArrowUp,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none() => Some(-1),
                _ => None,
            })
            .sum()
    })
}

fn preset_enter_pressed(ui: &Ui) -> bool {
    ui.input(|input| {
        input.raw.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.is_none()
            )
        })
    })
}

fn feedback_depth(route: &crate::vm::forge::modulation::RouteFeedback<'_>) -> String {
    if route.depth_overridden {
        crate::vm::forge::modulation::modulation_depth_display_text(
            route.base_depth,
            route.depth,
            route.depth_overridden,
        )
    } else {
        crate::vm::forge::modulation::modulation_depth_signed_text(route.depth)
    }
}

fn destination_feedback(ui: &mut Ui, draft: &Draft, key: &str) {
    let sources: Vec<String> = draft
        .routes_to(key)
        .iter()
        .map(|route| {
            let depth = feedback_depth(route);
            if let Some(via) = route.via {
                format!("{} via {via} depth {depth}", route.source)
            } else {
                format!("{} depth {depth}", route.source)
            }
        })
        .collect();
    if !sources.is_empty() {
        ui.colored_label(LILAC, format!("{key} ← {}", sources.join(", ")));
    }
}

fn source_rows(draft: &Draft, source: &str) -> Vec<String> {
    let direct = draft.routes_from(source).into_iter().map(|route| {
        (
            route.slot,
            format!("{} depth {}", route.destination, feedback_depth(&route)),
        )
    });
    let scaled = draft.routes_via(source).into_iter().map(|route| {
        (
            route.slot,
            format!(
                "{} scaling {} depth {}",
                route.destination,
                route.source,
                feedback_depth(&route)
            ),
        )
    });
    let mut rows: Vec<_> = direct.chain(scaled).collect();
    rows.sort_by_key(|(slot, _)| *slot);
    rows.into_iter().map(|(_, row)| row).collect()
}

fn source_feedback(ui: &mut Ui, draft: &Draft, source: &str) {
    let destinations = source_rows(draft, source);
    if !destinations.is_empty() {
        ui.colored_label(LILAC, format!("{source} → {}", destinations.join(", ")));
    }
}

fn registry_help(key: &str, detail: &str) -> String {
    match V1::get(key) {
        Some(d) if detail.is_empty() => d.help.to_owned(),
        Some(d) => format!("{} {detail}", d.help),
        None => detail.to_owned(),
    }
}

fn describe(r: egui::Response, label: &str, help: &str) -> egui::Response {
    r.ctx.accesskit_node_builder(r.id, |node| {
        node.set_label(label);
        node.set_description(help);
    });
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    r.on_hover_text(help)
}

fn describe_value(r: egui::Response, label: &str, value: &str, help: &str) -> egui::Response {
    r.ctx.accesskit_node_builder(r.id, |node| {
        node.set_label(label);
        node.set_value(value);
        node.set_description(help);
    });
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    r.on_hover_text(help)
}

fn describe_value_readout(
    r: egui::Response,
    label: &str,
    value: &str,
    help: &str,
) -> egui::Response {
    let enabled = r.enabled();
    let spoken = value.to_owned();
    r.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Label, enabled, spoken.clone())
    });
    describe_value(r, label, value, help)
}

fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1., theme::STROKE))
        .corner_radius(9)
        .inner_margin(13)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.colored_label(AQUA, RichText::new(title).strong());
            body(ui);
        });
}

fn plot_positive_sense(
    ui: &mut Ui,
    samples: &[f32],
    height: f32,
    color: Color32,
    sense: egui::Sense,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6., theme::BG);
    for i in 1..8 {
        p.vline(
            rect.left() + rect.width() * i as f32 / 8.,
            rect.y_range(),
            Stroke::new(1., theme::PANEL),
        );
    }
    for i in 1..4 {
        p.hline(
            rect.x_range(),
            rect.bottom() - rect.height() * i as f32 / 4.,
            Stroke::new(1., theme::STROKE),
        );
    }
    let n = samples.len().min(1024);
    if n >= 2 {
        let points: Vec<_> = (0..n)
            .map(|i| {
                let v = samples[i * (samples.len() - 1) / (n - 1)];
                pos2(
                    rect.left() + rect.width() * i as f32 / (n - 1) as f32,
                    rect.bottom() - 5. - v.clamp(0., 1.) * (rect.height() - 10.),
                )
            })
            .collect();
        p.add(egui::Shape::line(points, Stroke::new(2., color)));
    }
    p.hline(
        rect.x_range(),
        rect.bottom() - 4.,
        Stroke::new(1.5, theme::TEXT_DIM.gamma_multiply(0.45)),
    );
    response
}

fn plot_positive(ui: &mut Ui, samples: &[f32], height: f32, color: Color32) -> egui::Response {
    plot_positive_sense(ui, samples, height, color, egui::Sense::hover())
}

fn plot_positive_interactive(
    ui: &mut Ui,
    samples: &[f32],
    height: f32,
    color: Color32,
) -> egui::Response {
    plot_positive_sense(ui, samples, height, color, egui::Sense::click_and_drag())
}

fn plot_sense(
    ui: &mut Ui,
    samples: &[f32],
    height: f32,
    color: Color32,
    sense: egui::Sense,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6., theme::BG);
    for i in 1..16 {
        p.vline(
            rect.left() + rect.width() * i as f32 / 16.,
            rect.y_range(),
            Stroke::new(1., theme::PANEL),
        );
    }
    for i in 1..4 {
        p.hline(
            rect.x_range(),
            rect.top() + rect.height() * i as f32 / 4.,
            Stroke::new(1., theme::STROKE),
        );
    }
    let n = samples.len().min(2048);
    if n >= 2 {
        let points = (0..n)
            .map(|i| {
                let v = samples[i * (samples.len() - 1) / (n - 1)];
                pos2(
                    rect.left() + rect.width() * i as f32 / (n - 1) as f32,
                    rect.center().y
                        - if v.is_finite() {
                            v.clamp(-1., 1.) * height * 0.46
                        } else {
                            0.
                        },
                )
            })
            .collect();
        p.add(egui::Shape::line(points, Stroke::new(2., color)));
    }
    response
}

fn plot(ui: &mut Ui, samples: &[f32], height: f32, color: Color32) -> egui::Response {
    plot_sense(ui, samples, height, color, egui::Sense::hover())
}

fn plot_interactive(ui: &mut Ui, samples: &[f32], height: f32, color: Color32) -> egui::Response {
    plot_sense(ui, samples, height, color, egui::Sense::click_and_drag())
}
