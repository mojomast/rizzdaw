//! V10: immediate-mode projection of the local patch, with no document writes.
use crate::vm::forge::{
    Mapping, WOBBLE_RATES,
    analysis::LfoShape,
    browser::{
        FactoryBrowserItem, PresetBrowseKey, PresetBrowser, custom_preset_from_draft,
        factory_browser_frame, factory_browser_view, new_custom_preset_name,
        scoped_factory_metadata_query,
    },
    control as forge_control,
    envelope::{EnvelopeDrag, EnvelopeHandle, envelope_adsr_required_height, envelope_adsr_view},
    filter::FilterDrag,
    modulation::destinations,
    peak::OutputLevelMeasurement,
};
use crate::{
    theme::{
        self,
        signal::{AQUA, LILAC},
    },
    vm::forge::{Action, Draft, Inputs},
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
    preset_keyboard_scope: bool,
    preset_picker_was_open: bool,
    pending_playable_focus: Option<egui::Id>,
    save_name: String,
    save_preset_request: Option<crate::vm::forge::Preset>,
    custom_preset_capture: bool,
    sound: sound::Cache,
    direct_drag: Option<DirectDrag>,
    rotary_transactions: HashMap<String, forge_control::ScalarTransaction>,
    output_peaks: crate::vm::forge::peak::OutputPeakMeter,
    lfo: usize,
    env: usize,
}

fn production_rotary_control(key: &str) -> bool {
    forge_control::rotary_control_caption(key).is_some()
}

impl Editor {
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
        if let Some(measurement) = output_levels {
            if let Err(error) = self.output_peaks.observe(measurement) {
                self.error = Some(error);
            }
        } else {
            self.output_peaks.mark_unavailable();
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
                    ui.colored_label(theme::WARNING, error);
                }
            });
            if self.direct_drag.is_some() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.cancel_direct_drag(draft);
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(("forge-page", self.page))
                .auto_shrink([false, false])
                .show(ui, |ui| match self.page {
                    Page::Instrument => self.instrument_page(ui, draft, inputs),
                    Page::Playable => self.playable_page(ui, draft),
                    Page::Oscillators | Page::Filter => self.sound_page(ui, draft),
                    Page::Mod => self.modulation(ui, draft),
                });
        });
        action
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
                                let mut depth = feedback_depth(row);
                                if row.depth >= 0. && !depth.starts_with('+') {
                                    depth = format!("+{depth}");
                                }
                                ui.colored_label(LILAC, depth);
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

    fn instrument_page(&mut self, ui: &mut Ui, draft: &mut Draft, inputs: Inputs<'_>) {
        card(ui, "PRESETS", |ui| {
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
                if search_escape_focused && escape_pressed {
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
                        self.error = self
                            .browser
                            .preview_move(draft, inputs.presets, browse)
                            .err();
                    } else if search_focused && !picker_open && enter_pressed {
                        self.error = self
                            .browser
                            .preview_key(draft, inputs.presets, PresetBrowseKey::Submit)
                            .err();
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
                                                match self.browser.choose_match_named(
                                                    draft,
                                                    inputs.presets,
                                                    row.match_index,
                                                    &row.name,
                                                ) {
                                                    Ok(_) => egui::Popup::close_id(
                                                        ui.ctx(),
                                                        picker_id.with("popup"),
                                                    ),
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

    fn performance_card(&mut self, ui: &mut Ui, draft: &mut Draft, macros: &[Mapping]) {
        card(ui, "PERFORMANCE", |ui| {
            ui.horizontal_wrapped(|ui| {
                for m in macros {
                    self.mapped_control(ui, draft, &m.key, &m.label, Some(m));
                }
            });
        });
    }

    fn macro_matrix_card(&mut self, ui: &mut Ui, draft: &mut Draft) {
        card(ui, "MACROS  /  MATRIX SOURCES", |ui| {
            ui.horizontal_wrapped(|ui| {
                for i in 1..=8 {
                    self.control_sized(ui, draft, &format!("macro{i}"), &format!("Macro {i}"), 54.);
                }
            });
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
        format!("{:.2} (base {:.2})", route.depth, route.base_depth)
    } else {
        format!("{:.2}", route.depth)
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
