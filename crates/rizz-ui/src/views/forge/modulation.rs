use super::sound::contextual_destination_feedback;
use super::*;
use crate::vm::forge::{
    envelope::{
        EnvelopeRouteRole, EnvelopeTimeRulerView, envelope_target_selection_view, reset_envelope,
    },
    lfo::{
        LFO_SECTION_COMPACT_WIDTH, LFO_SECTION_MINIMUM_WIDTH, LfoChoiceCycleView, LfoChoiceView,
        LfoPreviewKind, LfoRateIncrementView, LfoRatePatternView, LfoScalarView,
        LfoSyncPreviewState, LfoSyncRatioState, LfoSyncRatioView, LfoSyncToFreeConversion,
        lfo_section_required_height, lfo_section_view, lfo_sync_ratio_view,
    },
    matrix::{
        MATRIX_SECTION_COMPACT_WIDTH, MATRIX_SECTION_MINIMUM_WIDTH, MatrixButtonAction,
        MatrixButtonView, MatrixChoiceView, MatrixDepthView, matrix_section_required_height,
        matrix_section_view,
    },
    matrix_inspection::{
        matrix_add_focus_id, matrix_destination_inspection_view, matrix_removal_focus_recovery,
        matrix_row_field_focus_id, matrix_row_remove_focus_id,
    },
    modulation::{RatePatternEdit, divisions},
};
use serde_json::Value;

fn choice(ui: &mut Ui, owner: &str, label: &str, value: &mut Value, options: &[&str], help: &str) {
    ui.label(label);
    let r = egui::ComboBox::from_id_salt((owner, label))
        .width(112.)
        .selected_text(value.as_str().unwrap_or("None"))
        .show_ui(ui, |ui| {
            for &option in options {
                if ui.selectable_label(*value == option, option).clicked() {
                    *value = json!(option);
                }
            }
        })
        .response;
    describe(r, &format!("{owner} · {label}"), help);
}

fn pattern_strip(ui: &mut Ui, pattern: &LfoRatePatternView, height: f32) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6., theme::BG);
    let total = pattern.total_ticks.max(1) as f32;
    let mut x = rect.left();
    for (i, step) in pattern.steps.iter().enumerate() {
        let width = rect.width() * step.length_ticks as f32 / total;
        let end = if i + 1 == pattern.steps.len() {
            rect.right()
        } else {
            (x + width).min(rect.right())
        };
        let step_rect = egui::Rect::from_min_max(
            pos2(x, rect.top() + 4.),
            pos2(end.max(x + 1.), rect.bottom() - 4.),
        );
        let color = if i % 2 == 0 { AQUA } else { LILAC };
        p.rect_filled(step_rect, 3., color.gamma_multiply(0.17));
        p.rect_stroke(
            step_rect,
            3.,
            Stroke::new(1., color.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
        if step_rect.width() >= 34. {
            p.text(
                step_rect.center(),
                egui::Align2::CENTER_CENTER,
                &step.rate,
                egui::FontId::proportional(11.),
                theme::TEXT,
            );
        }
        x = end;
    }
    response
}

fn envelope_time_ruler(ui: &mut Ui, ruler: &EnvelopeTimeRulerView) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ruler.bounds.height),
        egui::Sense::hover(),
    );
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        let x_scale = rect.width() / ruler.bounds.width.max(1.);
        let map_x = |x: f32| rect.left() + (x - ruler.bounds.x) * x_scale;
        let map_y = |y: f32| rect.top() + y - ruler.bounds.y;
        painter.line_segment(
            [
                pos2(rect.left(), map_y(ruler.bounds.y + 1.)),
                pos2(rect.right(), map_y(ruler.bounds.y + 1.)),
            ],
            Stroke::new(1., theme::STROKE),
        );
        for tick in &ruler.ticks {
            if let Some(leader) = tick.leader {
                painter.line_segment(
                    [
                        pos2(map_x(leader.start.x), map_y(leader.start.y)),
                        pos2(map_x(leader.end.x), map_y(leader.end.y)),
                    ],
                    Stroke::new(leader.width, theme::TEXT_DIM.gamma_multiply(0.36)),
                );
            }
            painter.line_segment(
                [
                    pos2(
                        map_x(tick.tick_bounds.center().x),
                        map_y(tick.tick_bounds.y),
                    ),
                    pos2(
                        map_x(tick.tick_bounds.center().x),
                        map_y(tick.tick_bounds.bottom()),
                    ),
                ],
                Stroke::new(1.25, theme::TEXT_DIM.gamma_multiply(0.72)),
            );
            let label_rect = egui::Rect::from_min_size(
                pos2(map_x(tick.label_bounds.x), map_y(tick.label_bounds.y)),
                vec2(tick.label_bounds.width * x_scale, tick.label_bounds.height),
            );
            painter.text(
                label_rect.center(),
                egui::Align2::CENTER_CENTER,
                &tick.label,
                theme::mono(8.5),
                if matches!(
                    tick.boundary,
                    crate::vm::forge::envelope::EnvelopeTimeBoundary::NoteOn
                        | crate::vm::forge::envelope::EnvelopeTimeBoundary::ReleaseEnd
                ) {
                    theme::TEXT
                } else {
                    theme::TEXT_DIM
                },
            );
        }
    }
    response
}

fn matrix_depth_detail(ui: &mut Ui, depth: &MatrixDepthView, width: f32) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, depth.bounds.height), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        let line_height = 11.;
        let top = rect.top() + ((rect.height() - line_height * 5.) * 0.5).max(0.);
        for (index, (text, color)) in [
            (&depth.effective_line_text, theme::TEXT),
            (&depth.preset_line_text, theme::TEXT_DIM),
            (&depth.range.display_text, theme::TEXT),
            (&depth.range.direction_display_text, theme::TEXT_DIM),
            (&depth.range.clipping_display_text, theme::TEXT_DIM),
        ]
        .into_iter()
        .enumerate()
        {
            painter.text(
                pos2(rect.left(), top + index as f32 * line_height),
                egui::Align2::LEFT_TOP,
                text,
                theme::mono(9.),
                color,
            );
        }
    }
    let detail_value = format!(
        "{} · {} · range {} · {} · {}",
        depth.effective_line_text,
        depth.preset_line_text,
        depth.range.display_text,
        depth.range.direction_display_text,
        depth.range.clipping_display_text
    );
    let detail_description = format!("{} {}", depth.display_text, depth.range.accessibility_text);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Label,
            ui.is_enabled(),
            detail_value.clone(),
        )
    });
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_description(detail_description.clone());
    });
    response.clone().on_hover_text(detail_description);
}

fn apply_matrix_depth_accessibility(ui: &mut Ui, depth: &MatrixDepthView) {
    let stored = egui::Id::unique(("forge-playable-rotary-id", depth.key.as_str()));
    if let Some(id) = ui.data_mut(|data| data.get_persisted::<egui::Id>(stored)) {
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_label(depth.accessibility_label.clone());
            node.set_value(depth.accessibility_value.clone());
            node.set_description(depth.accessibility_help.clone());
        });
    }
}

impl Editor {
    pub(super) fn modulation(&mut self, ui: &mut Ui, d: &mut Draft) {
        if ui.available_width() >= 1240. {
            ui.columns(3, |cols| {
                self.lfo_card(&mut cols[0], d);
                self.envelope(&mut cols[1], d);
                card(&mut cols[2], "MODULATION MATRIX", |ui| self.matrix(ui, d));
            });
        } else {
            if ui.available_width() >= 1080. {
                ui.columns(2, |cols| {
                    self.lfo_card(&mut cols[0], d);
                    self.envelope(&mut cols[1], d);
                });
            } else {
                self.lfo_card(ui, d);
                self.envelope(ui, d);
            }
            card(ui, "MODULATION MATRIX", |ui| self.matrix(ui, d));
        }
    }

    fn lfo_choice_control(&mut self, ui: &mut Ui, d: &mut Draft, lane: &LfoChoiceView) {
        if lane.role == crate::vm::forge::control::Role::CheckBox {
            let selected = lane.choices.iter().find(|choice| choice.selected);
            let target = lane.choices.iter().find(|choice| !choice.selected);
            let mut on = selected
                .and_then(|choice| choice.wire.as_bool())
                .unwrap_or(false);
            let enabled = target.is_some_and(|choice| choice.enabled);
            let response = ui.add_enabled(enabled, egui::Checkbox::new(&mut on, &lane.caption));
            let response = describe_value(
                response,
                &lane.accessibility_label,
                &lane.accessibility_value,
                &lane.accessibility_help,
            );
            if response.changed()
                && let Some(target) = target
            {
                self.error = d.set(&lane.key, target.wire.clone()).err();
            }
            return;
        }

        let mut selected_wire = None;
        ui.vertical(|ui| {
            ui.colored_label(theme::TEXT_DIM, &lane.caption);
            let response = egui::ComboBox::from_id_salt(&lane.key)
                .width(lane.bounds.width.clamp(86., 150.))
                .selected_text(&lane.value)
                .show_ui(ui, |ui| {
                    for option in &lane.choices {
                        let widget = egui::Button::selectable(option.selected, &option.label);
                        let response = ui.add_enabled(option.enabled, widget);
                        let help = option.disabled_reason.as_ref().map_or_else(
                            || lane.accessibility_help.clone(),
                            |reason| format!("{} {reason}", lane.accessibility_help),
                        );
                        let response = describe(response, &option.accessibility_label, &help);
                        if response.clicked() {
                            selected_wire = Some(option.wire.clone());
                        }
                    }
                })
                .response;
            describe_value(
                response,
                &lane.accessibility_label,
                &lane.accessibility_value,
                &lane.accessibility_help,
            );
        });
        if let Some(wire) = selected_wire {
            self.error = d.set(&lane.key, wire).err();
        }
    }

    fn lfo_cycle_control(&mut self, ui: &mut Ui, d: &mut Draft, lane: &LfoChoiceCycleView) {
        ui.vertical(|ui| {
            ui.colored_label(
                theme::TEXT_DIM,
                format!("{} · {}", lane.caption, lane.current_value),
            );
            let width = lane.bounds.width.clamp(86., 150.);
            let button = egui::Button::new(RichText::new(&lane.preview_text).size(9.5))
                .min_size(vec2(width, 18.));
            let response = ui.add_enabled(lane.enabled, button);
            let spoken_help = format!("{} {}", lane.accessibility_value, lane.accessibility_help);
            let response = describe_value(
                response,
                &lane.accessibility_label,
                &lane.accessibility_value,
                &spoken_help,
            );
            if response.clicked()
                && let Some(wire) = &lane.target_wire
            {
                self.error = d.set(&lane.key, wire.clone()).err();
            }
        });
    }

    fn lfo_rate_increment_control(
        &mut self,
        ui: &mut Ui,
        d: &mut Draft,
        lane: &LfoRateIncrementView,
    ) {
        let button = egui::Button::new(RichText::new(&lane.label).monospace().strong())
            .min_size(vec2(lane.bounds.width, lane.bounds.height));
        let response = ui.add_enabled(lane.enabled, button);
        let spoken_help = format!("{} {}", lane.accessibility_value, lane.accessibility_help);
        let response = describe_value(
            response,
            &lane.accessibility_label,
            &lane.accessibility_value,
            &spoken_help,
        );
        if response.clicked()
            && let Some(wire) = &lane.target_wire
        {
            self.error = d.set(&lane.key, wire.clone()).err();
        }
    }

    fn lfo_sync_to_free_control(&mut self, ui: &mut Ui, d: &mut Draft, number: usize) {
        let index = number - 1;
        let bpm = self
            .lfo_rate_context_host_supplied
            .then_some(self.lfo_rate_context.bpm);
        if let Some(conversion) = self.lfo_sync_to_free[index].clone() {
            let view = conversion.view(d, bpm, forge_control::LogicalRect::new(0., 0., 104., 18.));
            ui.horizontal(|ui| {
                let button = egui::Button::new(RichText::new(&view.text).size(9.5))
                    .min_size(vec2(104., 18.));
                let response = ui.add_enabled(view.enabled, button);
                let spoken_help =
                    format!("{} {}", view.accessibility_value, view.accessibility_help);
                let response = describe_value(
                    response,
                    &view.accessibility_label,
                    &view.accessibility_value,
                    &spoken_help,
                );
                if response.clicked() {
                    match conversion.commit(d, bpm) {
                        Ok(true) => {
                            self.lfo_sync_to_free[index] = None;
                            self.error = None;
                        }
                        Ok(false) => {
                            self.error = Some(
                                "synchronized-to-free conversion did not change the patch".into(),
                            );
                        }
                        Err(error) => {
                            self.error = Some(error);
                        }
                    }
                }
                let cancel = ui.add(
                    egui::Button::new(RichText::new("×").size(10.)).min_size(vec2(22., 18.)),
                );
                let cancel = describe(
                    cancel,
                    &format!("lfo{number} cancel synchronized-to-free conversion"),
                    "Discard the conversion preview without writing. The original synchronized division remains unchanged.",
                );
                if cancel.clicked() {
                    self.lfo_sync_to_free[index] = None;
                    self.error = None;
                }
            });
            return;
        }

        match LfoSyncToFreeConversion::capture(d, number, bpm) {
            Ok(preview) => {
                let text = format!("→ free {:.2} Hz", preview.target_base_hz);
                let button =
                    egui::Button::new(RichText::new(text).size(9.5)).min_size(vec2(86., 18.));
                let response = ui.add(button);
                let label = format!("lfo{number} synchronized-to-free conversion preview");
                let value = format!(
                    "Capture a preview converting {} at {} BPM to free-running {:.2} Hz without changing the patch.",
                    preview.division, preview.captured_bpm, preview.target_base_hz,
                );
                let help = "First activation captures the current tempo and target without writing. A second explicit activation commits only if tempo and synchronized state are unchanged; cancel leaves the original division untouched.";
                let response = describe_value(response, &label, &value, help);
                if response.clicked() {
                    self.lfo_sync_to_free[index] = Some(preview);
                    self.error = None;
                }
            }
            Err(error) => {
                let button =
                    egui::Button::new(RichText::new("free n/a").size(9.5)).min_size(vec2(64., 18.));
                let response = ui.add_enabled(false, button);
                describe_value(
                    response,
                    &format!("lfo{number} synchronized-to-free conversion preview"),
                    &format!("Conversion unavailable: {error}"),
                    "The preview is disabled before writing; the synchronized division remains unchanged.",
                );
            }
        }
    }

    fn lfo_scalar_control(&mut self, ui: &mut Ui, d: &mut Draft, lane: &LfoScalarView) {
        if lane.enabled {
            self.control_sized(ui, d, &lane.key, &lane.caption, lane.bounds.width);
        } else {
            ui.add_enabled_ui(false, |ui| {
                self.control_sized(ui, d, &lane.key, &lane.caption, lane.bounds.width);
            });
        }
    }

    fn lfo_card(&mut self, ui: &mut Ui, d: &mut Draft) {
        card(ui, "LOW FREQUENCY OSCILLATOR", |ui| {
            ui.horizontal_wrapped(|ui| {
                for i in 0..4 {
                    ui.selectable_value(&mut self.lfo, i, format!("LFO {}", i + 1));
                }
            });
            let number = self.lfo + 1;
            let prefix = format!("lfo{number}");
            let key = |suffix: &str| format!("{prefix}.{suffix}");
            let width = ui.available_width();
            if width < LFO_SECTION_MINIMUM_WIDTH {
                ui.colored_label(
                    theme::WARNING,
                    format!(
                        "LFO section requires at least {LFO_SECTION_MINIMUM_WIDTH:.0} logical points"
                    ),
                );
                return;
            }
            let compact = width < LFO_SECTION_COMPACT_WIDTH;
            let height = lfo_section_required_height(compact);
            let Ok(view) = lfo_section_view(d, number, width, height, self.lfo_rate_context) else {
                ui.colored_label(theme::WARNING, "Unavailable LFO section contract");
                return;
            };

            ui.horizontal_wrapped(|ui| {
                ui.colored_label(AQUA, RichText::new(&view.title).strong());
                describe(
                    ui.colored_label(theme::TEXT_DIM, &view.status_text),
                    &format!("{prefix} section status"),
                    &view.accessibility_status,
                );
            });
            describe(
                ui.colored_label(theme::TEXT_DIM, &view.rate_display.text),
                &format!("{prefix} rate conversion display"),
                &view.rate_display.accessibility_text,
            );
            describe(
                ui.colored_label(theme::TEXT_DIM, &view.rate_display.periods.text),
                &format!("{prefix} paired period display"),
                &view.rate_display.periods.accessibility_text,
            );
            let sync_preview_color = match view.rate_display.sync_preview.state {
                LfoSyncPreviewState::Available => theme::TEXT_DIM,
                LfoSyncPreviewState::NotApplicable => theme::TEXT_DIM.gamma_multiply(0.62),
                LfoSyncPreviewState::Unavailable => theme::WARNING,
            };
            ui.horizontal_wrapped(|ui| {
                describe(
                    ui.colored_label(sync_preview_color, &view.rate_display.sync_preview.text),
                    &format!("{prefix} nearest sync division preview"),
                    &view.rate_display.sync_preview.accessibility_text,
                );
                if view.rate_display.kind
                    == crate::vm::forge::lfo::LfoRateDisplayKind::FixedDivision
                {
                    self.lfo_sync_to_free_control(ui, d, number);
                }
            });
            if !view.inactive_summary.is_empty() {
                describe(
                    ui.colored_label(theme::TEXT_DIM, view.inactive_summary.join(" · ")),
                    &format!("{prefix} inactive control state"),
                    &view.accessibility_status,
                );
            }
            ui.horizontal_wrapped(|ui| {
                if view.frame.compact {
                    self.lfo_cycle_control(ui, d, &view.shape_cycle);
                    self.lfo_cycle_control(ui, d, &view.sync_cycle);
                } else {
                    self.lfo_choice_control(ui, d, &view.shape);
                    self.lfo_choice_control(ui, d, &view.sync);
                }
            });
            ui.horizontal_wrapped(|ui| {
                self.lfo_choice_control(ui, d, &view.origin);
                self.lfo_choice_control(ui, d, &view.global);
                self.lfo_choice_control(ui, d, &view.bipolar);
            });

            match view.preview.kind {
                LfoPreviewKind::Waveform => {
                    let gate = view.preview.gate_samples.as_ref();
                    let waveform_height = if gate.is_some() {
                        (view.preview.bounds.height - 22.).max(48.)
                    } else {
                        view.preview.bounds.height
                    };
                    let spoken_preview =
                        format!("LFO {number}: {}", view.preview.accessibility_value);
                    describe_value_readout(
                        plot(ui, &view.preview.samples, waveform_height, AQUA),
                        &view.preview.accessibility_label,
                        &spoken_preview,
                        &view.preview.accessibility_help,
                    );
                    if let Some(gate) = gate {
                        describe(
                            plot_positive(ui, gate, 18., LILAC),
                            &format!("{prefix} delay and fade preview"),
                            "Canonical modulation activation depth, including delay and fade.",
                        );
                    }
                }
                LfoPreviewKind::RatePattern => {
                    if let Some(pattern) = &view.preview.pattern {
                        let strip_height = if view.preview.gate_samples.is_some() {
                            (view.preview.bounds.height - 24.).max(42.)
                        } else {
                            view.preview.bounds.height
                        };
                        let response = pattern_strip(ui, pattern, strip_height);
                        let steps = pattern
                            .steps
                            .iter()
                            .map(|step| format!("{} at {}", step.length, step.rate))
                            .collect::<Vec<_>>()
                            .join(", ");
                        describe(
                            response,
                            &view.preview.accessibility_label,
                            &format!(
                                "Structural {} rate pattern with {} steps over {} ticks: {steps}. {}",
                                pattern.mode_label,
                                pattern.steps.len(),
                                pattern.total_ticks,
                                view.preview.accessibility_help,
                            ),
                        );
                        ui.colored_label(
                            theme::TEXT_DIM,
                            format!(
                                "{} phase  ·  {} steps  ·  {:.2} bars",
                                pattern.mode_label,
                                pattern.steps.len(),
                                pattern.total_ticks as f32 / 3840.,
                            ),
                        );
                        if let Some(gate) = &view.preview.gate_samples {
                            describe(
                                plot_positive(ui, gate, 18., LILAC),
                                &format!("{prefix} delay and fade preview"),
                                "Canonical modulation activation depth, including delay and fade.",
                            );
                        }
                    }
                }
                LfoPreviewKind::Unavailable => {
                    ui.colored_label(theme::TEXT_DIM, "Modulation preview unavailable");
                }
            }

            ui.horizontal_wrapped(|ui| {
                self.lfo_rate_increment_control(ui, d, &view.rate_increments.coarse_decrease);
                self.lfo_rate_increment_control(ui, d, &view.rate_increments.coarse_increase);
                ui.add_space(6.);
                self.lfo_rate_increment_control(ui, d, &view.rate_increments.fine_decrease);
                self.lfo_rate_increment_control(ui, d, &view.rate_increments.fine_increase);
                if !view.frame.compact {
                    describe(
                        ui.colored_label(theme::TEXT_DIM, &view.rate_increments.summary),
                        &format!("{prefix} rate increment state"),
                        &view.rate_increments.accessibility_summary,
                    );
                }
            });

            if view.frame.compact {
                ui.horizontal_wrapped(|ui| {
                    for (index, lane) in view.scalar_controls[..4].iter().enumerate() {
                        if index != 0 {
                            ui.add_space(8.);
                        }
                        self.lfo_scalar_control(ui, d, lane);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (index, lane) in view.scalar_controls[4..].iter().enumerate() {
                        if index != 0 {
                            ui.add_space(8.);
                        }
                        self.lfo_scalar_control(ui, d, lane);
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    for (index, lane) in view.scalar_controls.iter().enumerate() {
                        if index != 0 {
                            ui.add_space(8.);
                        }
                        self.lfo_scalar_control(ui, d, lane);
                    }
                });
            }

            if d.value(&key("shape")) == Some(json!("steps")) {
                ui.colored_label(theme::TEXT_DIM, "Step values");
                let count = d.value(&key("count")).and_then(|v| v.as_u64()).unwrap_or(2);
                ui.horizontal_wrapped(|ui| {
                    for n in 1..=count {
                        self.control(
                            ui,
                            d,
                            &key(&format!("step.{n}.value")),
                            &format!("Step {n}"),
                        );
                        self.control(
                            ui,
                            d,
                            &key(&format!("step.{n}.glide")),
                            &format!("Glide {n}"),
                        );
                    }
                });
            }
            source_feedback(ui, d, &prefix);
            let k = key("pattern");
            let len = d.patch()["set"][&k]["steps"].as_array().map_or(0, Vec::len);
            ui.push_id(&k, |ui| {
                let header = egui::CollapsingHeader::new(format!("Rate pattern  ·  {len} steps"))
                    .id_salt("pattern")
                    .show(ui, |ui| self.pattern_editor(ui, d, &k));
                describe(
                    header.header_response,
                    &format!("{k} · Rate pattern · {len} steps"),
                    &registry_help(&key("sync"), "Edit the repeating sequence of divisions."),
                );
            });
        });
    }

    fn pattern_editor(&mut self, ui: &mut Ui, d: &mut Draft, key: &str) {
        let sync = format!("{}.sync", key.trim_end_matches(".pattern"));
        let help = |detail: &str| registry_help(&sync, detail);
        let Some(mut pattern) = d.rate_pattern(key) else {
            if describe(
                ui.button("Start pattern"),
                &format!("{key} · Start pattern"),
                &help("Add four divisions, each lasting half a bar."),
            )
            .clicked()
            {
                self.error = d
                    .pattern(key, Some(RatePatternEdit::starter().into_value()))
                    .err();
            }
            return;
        };
        let original = pattern.clone();
        let mut continuous = pattern.mode() == "continuous";
        if describe(
            ui.checkbox(&mut continuous, "Continuous phase"),
            &format!("{key} · Continuous phase"),
            &registry_help(
                &key.replace(".pattern", ".phase"),
                "Keep phase across rate steps instead of resetting.",
            ),
        )
        .changed()
        {
            pattern.set_continuous(continuous);
        }
        let rates: Vec<_> = RatePatternEdit::rates().collect();
        let mut remove = None;
        for i in 0..pattern.len() {
            let Some(step) = pattern.step(i) else {
                continue;
            };
            let old_length = step.length.to_owned();
            let old_rate = step.rate.to_owned();
            let mut length = json!(step.length);
            let mut rate = json!(step.rate);
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let owner = format!("{key} · Step {}", i + 1);
                    choice(
                        ui,
                        &owner,
                        "Length",
                        &mut length,
                        divisions(),
                        &help("Length sets the duration of this step."),
                    );
                    choice(
                        ui,
                        &owner,
                        "Rate",
                        &mut rate,
                        &rates,
                        &help("Rate sets the beat division; hold freezes phase."),
                    );
                    if describe(
                        ui.button("Remove"),
                        &format!("{owner} · Remove"),
                        &help("Remove this step. Removing the last step clears the pattern."),
                    )
                    .clicked()
                    {
                        remove = Some(i);
                    }
                });
            });
            if let Some(value) = length.as_str().filter(|value| *value != old_length)
                && let Err(error) = pattern.set_step_length(i, value)
            {
                self.error = Some(error);
            }
            if let Some(value) = rate.as_str().filter(|value| *value != old_rate)
                && let Err(error) = pattern.set_step_rate(i, value)
            {
                self.error = Some(error);
            }
        }
        let mut empty = pattern.is_empty();
        if let Some(i) = remove {
            match pattern.remove_step(i) {
                Ok(became_empty) => empty = became_empty,
                Err(error) => self.error = Some(error),
            }
        }
        if describe(
            ui.add_enabled(
                pattern.len() < RatePatternEdit::MAX_STEPS,
                egui::Button::new("Add step"),
            ),
            &format!("{key} · Add step"),
            &help("Append a quarter-note step at eighth-note rate."),
        )
        .clicked()
        {
            self.error = pattern.add_step().err();
        }
        if empty
            || describe(
                ui.button("Clear pattern"),
                &format!("{key} · Clear pattern"),
                &help("Return to the oscillator's selected division."),
            )
            .clicked()
        {
            self.error = d.pattern(key, None).err();
            return;
        }
        if pattern != original {
            self.error = d.pattern(key, Some(pattern.into_value())).err();
        }
    }

    fn envelope(&mut self, ui: &mut Ui, d: &mut Draft) {
        card(ui, "ENVELOPE  /  ADSR", |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Ok(selection) = envelope_target_selection_view(d, self.env + 1) {
                    for target in &selection.targets {
                        let response =
                            ui.selectable_value(&mut self.env, target.number - 1, &target.title);
                        describe(
                            response,
                            &target.accessibility_label,
                            &target.accessibility_help,
                        );
                    }
                } else {
                    for i in 0..3 {
                        ui.selectable_value(&mut self.env, i, format!("Env {}", i + 1));
                    }
                }
            });
            let number = self.env + 1;
            let prefix = format!("env{number}");
            let color = [AQUA, LILAC, theme::WARNING][self.env];
            let width = ui.available_width();
            if width < crate::vm::forge::envelope::ENVELOPE_ADSR_MINIMUM_WIDTH {
                ui.colored_label(
                    theme::WARNING,
                    "Envelope section requires at least 280 logical points",
                );
                return;
            }
            let compact = width < crate::vm::forge::envelope::ENVELOPE_ADSR_COMPACT_WIDTH;
            let height = envelope_adsr_required_height(compact);
            let Ok(view) = envelope_adsr_view(d, number, width, height) else {
                ui.colored_label(theme::WARNING, "Unavailable envelope ADSR contract");
                return;
            };
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(color, RichText::new(&view.title).strong());
                describe(
                    ui.colored_label(theme::TEXT_DIM, &view.status_text),
                    "Envelope ADSR status",
                    &view.accessibility_status,
                );
            });
            self.envelope_plot(ui, d, number, view.preview.plot_bounds.height, color);
            let item_spacing_y = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y =
                crate::vm::forge::envelope::ENVELOPE_TIME_RULER_SPACING;
            let ruler_response = envelope_time_ruler(ui, &view.preview.ruler);
            ui.spacing_mut().item_spacing.y = item_spacing_y;
            describe(
                ruler_response,
                &view.preview.ruler.accessibility_label,
                &view.preview.ruler.accessibility_help,
            );
            ui.horizontal_wrapped(|ui| {
                describe(
                    ui.colored_label(theme::TEXT_DIM, &view.sustain_text),
                    "Envelope sustain feedback",
                    &view.accessibility_status,
                );
                describe(
                    ui.colored_label(theme::TEXT_DIM, &view.retrigger_text),
                    "Envelope retrigger feedback",
                    "Canonical envelope retrigger behavior. This controls how a new note gate enters the DSP envelope; it is not a visual-only setting.",
                );
            });
            ui.horizontal_wrapped(|ui| {
                for control in &view.adsr_controls {
                    self.control_sized(ui, d, &control.key, &control.caption, control.bounds.width);
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (index, control) in view.curve_controls.iter().enumerate() {
                    if index != 0 {
                        ui.add_space(6.);
                    }
                    self.control_sized(ui, d, &control.key, &control.caption, control.bounds.width);
                }
            });
            ui.horizontal_wrapped(|ui| {
                self.control(ui, d, &format!("{prefix}.retrigger"), "Retrigger");
                let reset = describe(
                    ui.add_enabled(view.reset.enabled, egui::Button::new(&view.reset.label)),
                    &view.reset.accessibility_label,
                    &view.reset.accessibility_help,
                );
                if reset.clicked() {
                    self.error = reset_envelope(d, number).err();
                }
            });
            describe(
                ui.colored_label(theme::TEXT_DIM, &view.routes_text),
                &format!("Envelope {number} assigned modulation targets"),
                &view.routes_text,
            );
            if !view.assigned_routes.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for row in &view.assigned_routes {
                        let color = match row.role {
                            EnvelopeRouteRole::Source => LILAC,
                            EnvelopeRouteRole::Via => AQUA,
                        };
                        describe(
                            ui.colored_label(color, &row.summary),
                            &row.accessibility_label,
                            &row.summary,
                        );
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                contextual_destination_feedback(ui, d, &format!("{prefix}."));
            });
        });
    }

    fn consume_matrix_pending_focus(&mut self, ui: &Ui, response: &egui::Response, focus_id: &str) {
        let frame = ui.ctx().cumulative_frame_nr();
        let expired = self
            .matrix_pending_focus
            .as_ref()
            .is_some_and(|(set_frame, _)| frame > set_frame + 2);
        if expired {
            self.matrix_pending_focus = None;
            return;
        }
        let matches = self
            .matrix_pending_focus
            .as_ref()
            .is_some_and(|(set_frame, id)| frame > *set_frame && id == focus_id);
        if matches {
            response.request_focus();
            response.scroll_to_me(None);
            self.matrix_pending_focus = None;
        }
    }

    fn matrix_choice_control(
        &mut self,
        ui: &mut Ui,
        d: &mut Draft,
        slot: u64,
        lane: &MatrixChoiceView,
    ) {
        let selected_text = lane
            .choices
            .iter()
            .find(|choice| choice.selected)
            .map_or(lane.value.clone(), |choice| choice.label.clone());
        let mut picked = None;
        let response = egui::ComboBox::from_id_salt(("matrix", slot, &lane.caption))
            .width(lane.bounds.width.max(72.))
            .truncate()
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                for choice in &lane.choices {
                    if ui
                        .selectable_label(choice.selected, &choice.label)
                        .clicked()
                    {
                        picked = Some(choice.wire.clone());
                    }
                }
            })
            .response;
        let response = describe(
            response,
            &lane.accessibility_label,
            &lane.accessibility_help,
        );
        self.consume_matrix_pending_focus(
            ui,
            &response,
            &matrix_row_field_focus_id(slot, lane.field),
        );
        if let Some(wire) = picked {
            self.error = d.set_route_field(slot, lane.field, wire.as_str()).err();
        }
    }

    fn matrix_button(&mut self, ui: &mut Ui, button: &MatrixButtonView) -> bool {
        let response = ui
            .add_enabled_ui(button.enabled, |ui| {
                ui.add_sized(
                    [button.bounds.width, button.bounds.height],
                    egui::Button::new(&button.label),
                )
            })
            .inner;
        let response = describe(
            response,
            &button.accessibility_label,
            &button.accessibility_help,
        );
        let focus_id = match button.action {
            MatrixButtonAction::RemoveRoute => matrix_row_remove_focus_id(button.slot),
            MatrixButtonAction::AddRoute => matrix_add_focus_id(button.slot),
        };
        self.consume_matrix_pending_focus(ui, &response, &focus_id);
        response.clicked()
    }

    fn remove_matrix_route(&mut self, ui: &Ui, d: &mut Draft, before_slots: &[u64], slot: u64) {
        self.error = d.set_route_present(slot, false).err();
        if self.error.is_some() {
            return;
        }
        let after_slots = d
            .routes()
            .iter()
            .filter_map(|route| route["slot"].as_u64())
            .collect::<Vec<_>>();
        match matrix_removal_focus_recovery(
            before_slots,
            slot,
            &after_slots,
            d.first_free_route_slot(),
        ) {
            Ok(recovery) => {
                self.matrix_pending_focus =
                    recovery.map(|recovery| (ui.ctx().cumulative_frame_nr(), recovery.focus_id));
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn matrix_destination_inspection(&mut self, ui: &mut Ui, d: &Draft) {
        let view = match matrix_destination_inspection_view(d) {
            Ok(view) => view,
            Err(error) => {
                ui.colored_label(theme::WARNING, error);
                return;
            }
        };
        if view.total_route_count == 0 {
            return;
        }
        ui.add_space(4.);
        describe(
            ui.colored_label(
                theme::TEXT_DIM,
                format!("Inspect by destination · {}", view.status_text),
            ),
            "Matrix destination inspection status",
            &view.accessibility_status,
        );
        for group in &view.groups {
            describe(
                ui.colored_label(
                    AQUA,
                    format!(
                        "{} · {} {}",
                        group.destination,
                        group.route_count,
                        if group.route_count == 1 {
                            "route"
                        } else {
                            "routes"
                        }
                    ),
                ),
                &format!("Matrix inspection destination {}", group.destination),
                &format!(
                    "{} {} modulate {}. Entries are read-only and keep their original matrix row order targets.",
                    group.route_count,
                    if group.route_count == 1 {
                        "route"
                    } else {
                        "routes"
                    },
                    group.destination
                ),
            );
            for entry in &group.entries {
                ui.horizontal_wrapped(|ui| {
                    describe(
                        ui.colored_label(LILAC, &entry.display_text),
                        &format!("Matrix inspection slot {}", entry.slot),
                        &entry.accessibility_text,
                    );
                    let response = describe(
                        ui.button(&entry.jump_label),
                        &entry.jump_accessibility_label,
                        &entry.accessibility_text,
                    );
                    if response.clicked() {
                        self.matrix_pending_focus = Some((
                            ui.ctx().cumulative_frame_nr(),
                            entry.jump_target.first_focus_id.clone(),
                        ));
                    }
                });
            }
        }
    }

    fn sync_ratio_overview(&self, d: &Draft, width: f32) -> Option<LfoSyncRatioView> {
        let bpm = self
            .lfo_rate_context_host_supplied
            .then_some(self.lfo_rate_context.bpm);
        let bounds = forge_control::LogicalRect::new(0., 0., width, 18.);
        let mut fallback = None;
        for (lfo_a, lfo_b) in [(1, 2), (1, 3), (1, 4), (2, 3), (2, 4), (3, 4)] {
            if let Ok(view) = lfo_sync_ratio_view(d, lfo_a, lfo_b, bpm, bounds) {
                if view.state == LfoSyncRatioState::Available {
                    return Some(view);
                }
                if fallback.is_none() {
                    fallback = Some(view);
                }
            }
        }
        fallback
    }

    fn matrix(&mut self, ui: &mut Ui, d: &mut Draft) {
        let width = ui.available_width();
        if width < MATRIX_SECTION_MINIMUM_WIDTH {
            ui.colored_label(
                theme::WARNING,
                format!(
                    "Modulation matrix requires at least {MATRIX_SECTION_MINIMUM_WIDTH} logical points"
                ),
            );
            return;
        }
        let compact = width < MATRIX_SECTION_COMPACT_WIDTH;
        let row_count = d.routes().len();
        let can_add = d.first_free_route_slot().is_some();
        let height = matrix_section_required_height(compact, row_count, can_add);
        let view = match matrix_section_view(d, width, height) {
            Ok(view) => view,
            Err(error) => {
                ui.colored_label(theme::WARNING, error);
                return;
            }
        };
        describe(
            ui.colored_label(theme::TEXT_DIM, &view.status_text),
            "Modulation matrix status",
            &view.accessibility_status,
        );
        if let Some(sync_ratio) = self.sync_ratio_overview(d, width) {
            let color = match sync_ratio.state {
                LfoSyncRatioState::Available => theme::TEXT_DIM,
                LfoSyncRatioState::NotApplicable => theme::TEXT_DIM.gamma_multiply(0.62),
                LfoSyncRatioState::Unavailable => theme::WARNING,
            };
            let response =
                ui.add(egui::Label::new(RichText::new(&sync_ratio.text).color(color)).truncate());
            describe_value_readout(
                response,
                "synchronized LFO period ratio",
                &sync_ratio.accessibility_text,
                "Exact read-only synchronized-period relationship. It never modifies the patch.",
            );
        }
        for row in &view.rows {
            ui.push_id(row.slot, |ui| {
                ui.add_space(4.);
                if view.frame.compact {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(LILAC, format!("{:02}", row.slot));
                        self.matrix_choice_control(ui, d, row.slot, &row.source);
                    });
                    ui.horizontal_wrapped(|ui| {
                        self.matrix_choice_control(ui, d, row.slot, &row.via);
                        self.matrix_choice_control(ui, d, row.slot, &row.destination);
                    });
                    ui.horizontal_wrapped(|ui| {
                        self.control_sized(
                            ui,
                            d,
                            &row.depth.key,
                            &row.depth.caption,
                            row.depth.bounds.width,
                        );
                        apply_matrix_depth_accessibility(ui, &row.depth);
                        matrix_depth_detail(ui, &row.depth, row.depth_detail_bounds.width);
                        if self.matrix_button(ui, &row.remove) {
                            let before_slots =
                                view.rows.iter().map(|row| row.slot).collect::<Vec<_>>();
                            self.remove_matrix_route(ui, d, &before_slots, row.slot);
                        }
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(LILAC, format!("{:02}", row.slot));
                        self.matrix_choice_control(ui, d, row.slot, &row.source);
                        self.matrix_choice_control(ui, d, row.slot, &row.via);
                        self.matrix_choice_control(ui, d, row.slot, &row.destination);
                        self.control_sized(
                            ui,
                            d,
                            &row.depth.key,
                            &row.depth.caption,
                            row.depth.bounds.width,
                        );
                        apply_matrix_depth_accessibility(ui, &row.depth);
                        matrix_depth_detail(ui, &row.depth, row.depth_detail_bounds.width);
                        if self.matrix_button(ui, &row.remove) {
                            let before_slots =
                                view.rows.iter().map(|row| row.slot).collect::<Vec<_>>();
                            self.remove_matrix_route(ui, d, &before_slots, row.slot);
                        }
                    });
                }
                ui.add_space(4.);
            });
        }
        if let Some(add) = &view.add_route {
            ui.horizontal(|ui| {
                if self.matrix_button(ui, add) {
                    self.error = d.set_route_present(add.slot, true).err();
                }
            });
        }
        self.matrix_destination_inspection(ui, d);
    }
}
