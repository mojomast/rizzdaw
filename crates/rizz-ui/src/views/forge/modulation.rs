use super::sound::contextual_destination_feedback;
use super::*;
use crate::vm::forge::{
    lfo::{
        LFO_SECTION_COMPACT_WIDTH, LFO_SECTION_MINIMUM_WIDTH, LfoChoiceView, LfoPreviewKind,
        LfoRatePatternView, LfoScalarView, lfo_section_required_height, lfo_section_view,
    },
    matrix::{
        MATRIX_SECTION_COMPACT_WIDTH, MATRIX_SECTION_MINIMUM_WIDTH, MatrixButtonView,
        MatrixChoiceView, matrix_section_required_height, matrix_section_view,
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
        let label = format!("{} · {}", lane.caption, lane.key);
        if lane.role == crate::vm::forge::control::Role::CheckBox {
            let selected = lane.choices.iter().find(|choice| choice.selected);
            let target = lane.choices.iter().find(|choice| !choice.selected);
            let mut on = selected
                .and_then(|choice| choice.wire.as_bool())
                .unwrap_or(false);
            let enabled = target.is_some_and(|choice| choice.enabled);
            let response = ui.add_enabled(enabled, egui::Checkbox::new(&mut on, &lane.caption));
            let response = describe(response, &label, &lane.accessibility_help);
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
                        let response = if let Some(reason) = &option.disabled_reason {
                            response.on_hover_text(reason)
                        } else {
                            response
                        };
                        if response.clicked() {
                            selected_wire = Some(option.wire.clone());
                        }
                    }
                })
                .response;
            describe(response, &label, &lane.accessibility_help);
        });
        if let Some(wire) = selected_wire {
            self.error = d.set(&lane.key, wire).err();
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
            let Ok(view) = lfo_section_view(d, number, width, height) else {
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
            if !view.inactive_summary.is_empty() {
                describe(
                    ui.colored_label(theme::TEXT_DIM, view.inactive_summary.join(" · ")),
                    &format!("{prefix} inactive control state"),
                    &view.accessibility_status,
                );
            }
            ui.horizontal_wrapped(|ui| {
                self.lfo_choice_control(ui, d, &view.shape);
                self.lfo_choice_control(ui, d, &view.sync);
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
                    describe(
                        plot(ui, &view.preview.samples, waveform_height, AQUA),
                        &view.preview.accessibility_label,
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
                for i in 0..3 {
                    ui.selectable_value(&mut self.env, i, format!("Env {}", i + 1));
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
            self.envelope_plot(ui, d, number, view.preview.bounds.height, color);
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
            self.control(ui, d, &format!("{prefix}.retrigger"), "Retrigger");
            source_feedback(ui, d, &prefix);
            ui.horizontal_wrapped(|ui| {
                contextual_destination_feedback(ui, d, &format!("{prefix}."));
            });
        });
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
        describe(
            response,
            &lane.accessibility_label,
            &lane.accessibility_help,
        );
        if let Some(wire) = picked {
            self.error = d.set_route_field(slot, lane.field, wire.as_str()).err();
        }
    }

    fn matrix_button(&mut self, ui: &mut Ui, button: &MatrixButtonView) -> bool {
        describe(
            ui.add_enabled(button.enabled, egui::Button::new(&button.label)),
            &button.accessibility_label,
            &button.accessibility_help,
        )
        .clicked()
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
                        if self.matrix_button(ui, &row.remove) {
                            self.error = d.set_route_present(row.slot, false).err();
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
                        if self.matrix_button(ui, &row.remove) {
                            self.error = d.set_route_present(row.slot, false).err();
                        }
                    });
                }
                ui.add_space(4.);
            });
        }
        if let Some(add) = &view.add_route
            && self.matrix_button(ui, add)
        {
            self.error = d.set_route_present(add.slot, true).err();
        }
    }
}
