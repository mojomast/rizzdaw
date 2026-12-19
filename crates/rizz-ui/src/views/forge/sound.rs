use super::*;
use crate::vm::forge::analysis::{EnvelopeShape, Frames, Response, ResponseCurve};
use crate::vm::forge::envelope::handle_layout as envelope_handle_layout;
use crate::vm::forge::filter::{
    FILTER_RESPONSE_COMPACT_WIDTH, FILTER_RESPONSE_MINIMUM_WIDTH, FilterResponseSectionView,
    filter_response_required_height, filter_response_view, handle_layout as filter_handle_layout,
};
use crate::vm::forge::oscillator::{
    OSCILLATOR_SECTION_COMPACT_WIDTH, OSCILLATOR_SECTION_MINIMUM_WIDTH,
    OSCILLATOR_SECTION_VALUE_SUFFIXES, OscillatorSectionView, oscillator_key,
    oscillator_section_required_height, oscillator_section_view_with_frames,
};
use crate::vm::forge::voice::{
    VOICE_SECTION_COMPACT_WIDTH, VOICE_SECTION_MINIMUM_WIDTH, VoiceChoiceView, VoiceScalarView,
    voice_section_required_height, voice_section_view,
};
use rizz_dsp::forge::recipes;
use serde_json::Value;
use std::sync::Arc;
use std::thread::JoinHandle;

pub(super) type OscillatorSectionCache = (
    OscillatorSectionSettings,
    u32,
    u32,
    Arc<OscillatorSectionView>,
);

#[derive(Clone, PartialEq)]
pub(super) struct OscillatorSectionSettings([Value; OSCILLATOR_SECTION_VALUE_SUFFIXES.len()]);

fn oscillator_section_settings(draft: &Draft, number: usize) -> OscillatorSectionSettings {
    OscillatorSectionSettings(std::array::from_fn(|index| {
        oscillator_key(number, OSCILLATOR_SECTION_VALUE_SUFFIXES[index])
            .and_then(|key| draft.value(key))
            .unwrap_or_default()
    }))
}

#[derive(Default)]
pub(super) struct Cache {
    pub(super) frames: [Option<Frames>; 2],
    workers: [Option<JoinHandle<Frames>>; 2],
    pub(super) filters: [Option<(Response, ResponseCurve)>; 2],
    pub(super) filter_sections: [Option<(Response, u32, u32, FilterResponseSectionView)>; 2],
    pub(super) oscillator_sections: [Option<OscillatorSectionCache>; 2],
    pub(super) envelopes: [Option<(EnvelopeShape, Vec<f32>)>; 3],
}

fn primary_release_pos(ui: &Ui) -> Option<egui::Pos2> {
    ui.input(|input| {
        input.raw.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } => Some(*pos),
            _ => None,
        })
    })
}

pub(super) fn contextual_destination_feedback(ui: &mut Ui, d: &Draft, prefix: &str) {
    for descriptor in destinations()
        .iter()
        .filter(|descriptor| descriptor.key.starts_with(prefix))
    {
        destination_feedback(ui, d, descriptor.key);
    }
}

impl Editor {
    fn host_reserved_direct_modifiers(ui: &Ui) -> bool {
        ui.input(|input| {
            crate::vm::forge::control::rotary_input_modifiers(
                input.modifiers.shift,
                input.modifiers.ctrl,
                input.modifiers.alt,
                input.modifiers.command || input.modifiers.mac_cmd,
            )
            .host_reserved
        })
    }

    pub(super) fn cancel_direct_drag(&mut self, d: &mut Draft) {
        let Some(state) = self.direct_drag.take() else {
            return;
        };
        let result = match state {
            DirectDrag::Oscillator { transaction, .. } => transaction.cancel(d),
            DirectDrag::Envelope { drag, .. } => drag.cancel(d),
            DirectDrag::Filter { drag, .. } => drag.cancel(d),
        };
        if let Err(error) = result {
            self.error = Some(error);
        }
    }

    fn oscillator_drag_change_at(&mut self, d: &mut Draft, pos: egui::Pos2) {
        if let Some(DirectDrag::Oscillator {
            transaction,
            origin,
            width,
            ..
        }) = &mut self.direct_drag
        {
            let travel = f64::from((pos.x - origin.x) / *width);
            let position = (transaction.baseline_normalized() + travel).clamp(0., 1.);
            if let Err(error) =
                transaction.change(d, crate::vm::forge::control::Gesture::SetPosition(position))
            {
                self.error = Some(error);
            }
        }
    }

    pub(super) fn oscillator_direct(
        &mut self,
        ui: &Ui,
        d: &mut Draft,
        number: usize,
        response: &egui::Response,
    ) {
        if Self::host_reserved_direct_modifiers(ui) {
            self.cancel_direct_drag(d);
            return;
        }
        if response.drag_started_by(egui::PointerButton::Primary) && self.direct_drag.is_none() {
            let origin = ui.input(|input| input.pointer.press_origin());
            let key = format!("osc{number}.pos");
            if let (Some(origin), Some(transaction)) = (
                origin,
                crate::vm::forge::control::ScalarTransaction::begin(d, &key),
            ) {
                self.direct_drag = Some(DirectDrag::Oscillator {
                    transaction,
                    number,
                    origin,
                    width: response.rect.width().max(1.),
                });
            }
        }
        let active = matches!(
            &self.direct_drag,
            Some(DirectDrag::Oscillator { number: n, .. }) if *n == number
        );
        if !active {
            return;
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = response.interact_pointer_pos() {
                self.oscillator_drag_change_at(d, pos);
            }
        }
        if response.drag_stopped() {
            if let Some(pos) = primary_release_pos(ui).or_else(|| response.interact_pointer_pos()) {
                self.oscillator_drag_change_at(d, pos);
            }
            if let Some(DirectDrag::Oscillator { transaction, .. }) = self.direct_drag.take()
                && let Err(error) = transaction.commit(d)
            {
                self.error = Some(error);
            }
        }
    }

    fn filter_drag_change_at(&mut self, d: &mut Draft, pos: egui::Pos2) {
        if let Some(DirectDrag::Filter {
            drag,
            origin,
            width,
            height,
            ..
        }) = &mut self.direct_drag
        {
            let cutoff = f64::from((pos.x - origin.x) / *width);
            let resonance = f64::from((origin.y - pos.y) / *height);
            if let Err(error) = drag.change(d, cutoff, resonance) {
                self.error = Some(error);
            }
        }
    }

    fn envelope_drag_change_at(&mut self, d: &mut Draft, pos: egui::Pos2) {
        if let Some(DirectDrag::Envelope {
            drag,
            origin,
            width,
            height,
            preview_total_seconds,
            ..
        }) = &mut self.direct_drag
        {
            let seconds =
                f64::from((pos.x - origin.x) / *width * (*preview_total_seconds).max(0.001));
            let level = f64::from((origin.y - pos.y) / *height);
            if let Err(error) = drag.change(d, seconds, level) {
                self.error = Some(error);
            }
        }
    }

    fn filter_direct(&mut self, ui: &Ui, d: &mut Draft, number: usize, response: &egui::Response) {
        if Self::host_reserved_direct_modifiers(ui) {
            self.cancel_direct_drag(d);
            return;
        }
        if response.drag_started_by(egui::PointerButton::Primary) && self.direct_drag.is_none() {
            let origin = ui.input(|input| input.pointer.press_origin());
            if let (Some(origin), Some(drag)) = (origin, FilterDrag::begin(d, number)) {
                self.direct_drag = Some(DirectDrag::Filter {
                    drag,
                    number,
                    origin,
                    width: response.rect.width().max(1.),
                    height: response.rect.height().max(1.),
                });
            }
        }
        let active = matches!(
            &self.direct_drag,
            Some(DirectDrag::Filter { number: n, .. }) if *n == number
        );
        if !active {
            return;
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = response.interact_pointer_pos() {
                self.filter_drag_change_at(d, pos);
            }
        }
        if response.drag_stopped() {
            if let Some(pos) = primary_release_pos(ui).or_else(|| response.interact_pointer_pos()) {
                self.filter_drag_change_at(d, pos);
            }
            if let Some(DirectDrag::Filter { drag, .. }) = self.direct_drag.take()
                && let Err(error) = drag.commit(d)
            {
                self.error = Some(error);
            }
        }
    }

    fn envelope_hit(
        rect: egui::Rect,
        pos: egui::Pos2,
        shape: &EnvelopeShape,
    ) -> Option<EnvelopeHandle> {
        let mut nearest = None;
        for item in envelope_handle_layout(shape) {
            let center = pos2(
                rect.left() + rect.width() * item.x,
                rect.bottom() - 5. - item.level.clamp(0., 1.) * (rect.height() - 10.),
            );
            let distance = (center - pos).length();
            if distance <= 28. && nearest.is_none_or(|(_, best)| distance < best) {
                nearest = Some((item.handle, distance));
            }
        }
        nearest.map(|(handle, _)| handle)
    }

    fn envelope_direct(
        &mut self,
        ui: &Ui,
        d: &mut Draft,
        number: usize,
        response: &egui::Response,
        shape: &EnvelopeShape,
    ) {
        if Self::host_reserved_direct_modifiers(ui) {
            self.cancel_direct_drag(d);
            return;
        }
        if response.drag_started_by(egui::PointerButton::Primary) && self.direct_drag.is_none() {
            let origin = ui.input(|input| input.pointer.press_origin());
            if let Some(origin) = origin
                && let Some(handle) = Self::envelope_hit(response.rect, origin, shape)
                && let Some(drag) = EnvelopeDrag::begin(d, handle, number)
            {
                self.direct_drag = Some(DirectDrag::Envelope {
                    drag,
                    number,
                    origin,
                    width: response.rect.width().max(1.),
                    height: response.rect.height().max(1.),
                    preview_total_seconds: shape.preview_total_seconds(),
                });
            }
        }
        let active = matches!(
            &self.direct_drag,
            Some(DirectDrag::Envelope { number: n, .. }) if *n == number
        );
        if !active {
            return;
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = response.interact_pointer_pos() {
                self.envelope_drag_change_at(d, pos);
            }
        }
        if response.drag_stopped() {
            if let Some(pos) = primary_release_pos(ui).or_else(|| response.interact_pointer_pos()) {
                self.envelope_drag_change_at(d, pos);
            }
            if let Some(DirectDrag::Envelope { drag, .. }) = self.direct_drag.take()
                && let Err(error) = drag.commit(d)
            {
                self.error = Some(error);
            }
        }
    }

    fn voice_choice_control(&mut self, ui: &mut Ui, d: &mut Draft, lane: &VoiceChoiceView) {
        let label = format!("{} · {}", lane.caption, lane.key);
        let mut selected_wire = None;
        ui.add_enabled_ui(lane.enabled, |ui| {
            ui.vertical_centered(|ui| {
                ui.colored_label(theme::TEXT_DIM, &lane.caption);
                let response = egui::ComboBox::from_id_salt(("forge-voice", &lane.key))
                    .width((lane.bounds.width - 8.).clamp(92., 132.))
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
        });
        if let Some(wire) = selected_wire {
            self.error = d.set(&lane.key, wire).err();
        }
    }

    fn voice_scalar_control(&mut self, ui: &mut Ui, d: &mut Draft, lane: &VoiceScalarView) {
        if lane.enabled {
            self.control_sized(ui, d, &lane.key, &lane.caption, lane.bounds.width);
        } else {
            ui.add_enabled_ui(false, |ui| {
                self.control_sized(ui, d, &lane.key, &lane.caption, lane.bounds.width);
            });
        }
    }

    fn voice_detail_section(&mut self, ui: &mut Ui, d: &mut Draft) {
        let width = ui.available_width();
        if width < VOICE_SECTION_MINIMUM_WIDTH {
            ui.colored_label(
                theme::WARNING,
                format!(
                    "Voice section requires at least {VOICE_SECTION_MINIMUM_WIDTH:.0} logical points; host scrolling or expansion is required"
                ),
            );
            return;
        }
        let height = match voice_section_required_height(width) {
            Ok(height) => height,
            Err(error) => {
                ui.colored_label(theme::WARNING, format!("Voice section: {error}"));
                return;
            }
        };
        let view = match voice_section_view(d, width, height) {
            Ok(view) => view,
            Err(error) => {
                ui.colored_label(theme::WARNING, format!("Voice section: {error}"));
                return;
            }
        };
        let compact = width < VOICE_SECTION_COMPACT_WIDTH;
        debug_assert_eq!(compact, view.frame.compact);
        let (outer, _) = ui.allocate_exact_size(
            egui::vec2(
                width.max(VOICE_SECTION_MINIMUM_WIDTH),
                view.frame.required_height,
            ),
            egui::Sense::hover(),
        );
        let bounds = view.frame.status_bounds;
        let rect = egui::Rect::from_min_size(
            outer.min + egui::vec2(bounds.x, bounds.y),
            egui::vec2(bounds.width, bounds.height),
        );
        let mut text_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let response = text_ui.colored_label(
            theme::TEXT_DIM,
            egui::RichText::new(&view.status_text).size(if compact { 10. } else { 11. }),
        );
        describe(
            response,
            &format!("{} status", view.title),
            &view.accessibility_status,
        );
        for item in &view.frame.items {
            let rect = egui::Rect::from_min_size(
                outer.min + egui::vec2(item.bounds.x, item.bounds.y),
                egui::vec2(item.bounds.width, item.bounds.height),
            );
            let mut control_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .id_salt(("forge-voice-control", item.key)),
            );
            match item.key {
                "mode" => self.voice_choice_control(&mut control_ui, d, &view.mode),
                "polyphony" => self.voice_scalar_control(&mut control_ui, d, &view.polyphony),
                "routing" => self.voice_choice_control(&mut control_ui, d, &view.routing),
                "glide.time" => self.voice_scalar_control(&mut control_ui, d, &view.glide_time),
                "glide.trigger" => {
                    self.voice_choice_control(&mut control_ui, d, &view.glide_trigger);
                }
                "glide.type" => self.voice_choice_control(&mut control_ui, d, &view.glide_type),
                _ => (),
            }
        }
        if !view.inactive_summary.is_empty() {
            ui.colored_label(theme::TEXT_DIM, view.inactive_summary.join(" · "));
        }
    }

    fn oscillator_detail_section(
        &mut self,
        ui: &mut Ui,
        d: &mut Draft,
        number: usize,
        color: Color32,
    ) {
        let width = ui.available_width();
        if width < OSCILLATOR_SECTION_MINIMUM_WIDTH {
            ui.colored_label(
                theme::WARNING,
                format!(
                    "Oscillator section requires at least {OSCILLATOR_SECTION_MINIMUM_WIDTH:.0} pt width; host scrolling or expansion is required"
                ),
            );
            return;
        }
        let compact = width < OSCILLATOR_SECTION_COMPACT_WIDTH;
        let height = oscillator_section_required_height(compact);
        let settings = oscillator_section_settings(d, number);
        let Some(table) = settings.0[0].as_str().map(str::to_owned) else {
            ui.colored_label(theme::WARNING, "Oscillator table is unavailable");
            return;
        };
        let Some(recipe) = recipes::find(&table) else {
            ui.colored_label(theme::WARNING, format!("Unknown oscillator table: {table}"));
            return;
        };
        let i = number - 1;
        if self.sound.workers[i]
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(job) = self.sound.workers[i].take()
        {
            self.sound.frames[i] = job.join().ok();
        }
        let frames_ready = self.sound.frames[i]
            .as_ref()
            .is_some_and(|frames| frames.name == recipe.name);
        if !frames_ready {
            if self.sound.workers[i].is_none() {
                self.sound.workers[i] = Some(std::thread::spawn(move || Frames::build(recipe)));
            }
            ui.add_sized(
                [ui.available_width(), 120.],
                egui::Label::new("Preparing table…"),
            );
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }

        let width_bits = width.to_bits();
        let height_bits = height.to_bits();
        let cache_current = self.sound.oscillator_sections[i].as_ref().is_some_and(
            |(previous, cached_width, cached_height, _)| {
                previous == &settings
                    && *cached_width == width_bits
                    && *cached_height == height_bits
            },
        );
        let mut load_error = None;
        if !cache_current {
            match self.sound.frames[i]
                .as_ref()
                .map(|frames| oscillator_section_view_with_frames(d, number, width, height, frames))
            {
                Some(Ok(view)) => {
                    self.sound.oscillator_sections[i] =
                        Some((settings, width_bits, height_bits, Arc::new(view)));
                }
                Some(Err(error)) => load_error = Some(error),
                None => load_error = Some("oscillator frame bank is unavailable".into()),
            }
        }
        let cached_view = self.sound.oscillator_sections[i]
            .as_ref()
            .map(|(_, _, _, view)| Arc::clone(view));
        if let Some(error) = load_error {
            ui.colored_label(theme::WARNING, format!("Oscillator section: {error}"));
            return;
        }
        let Some(view) = cached_view else {
            return;
        };

        describe(
            ui.colored_label(theme::TEXT_DIM, &view.status_text),
            &view.title,
            &view.accessibility_status,
        );
        ui.horizontal_wrapped(|ui| {
            self.control(ui, d, &view.table.key, &view.table.caption);
            self.control(ui, d, &view.warp_mode.key, &view.warp_mode.caption);
        });
        let touch_active = ui.input(|input| input.any_touches());
        let plot_response = if touch_active {
            plot(ui, &view.preview.samples, view.preview.bounds.height, color)
        } else {
            plot_interactive(ui, &view.preview.samples, view.preview.bounds.height, color)
                .on_hover_cursor(egui::CursorIcon::Grab)
        };
        let help = if touch_active {
            "Canonical interpolated wavetable frame at the current oscillator position. Use the Position control for touch adjustment so vertical swipes remain available for scrolling."
        } else {
            view.preview.accessibility_help.as_str()
        };
        let response = describe(plot_response, &view.preview.accessibility_label, help);
        oscillator_position_marker(ui, response.rect, view.preview.position, color);
        self.oscillator_direct(ui, d, number, &response);
        ui.horizontal_wrapped(|ui| {
            for control in &view.primary_controls {
                self.control_sized(ui, d, &control.key, &control.caption, control.bounds.width);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for control in &view.tuning_controls {
                self.control_sized(ui, d, &control.key, &control.caption, control.bounds.width);
            }
        });
    }

    pub(super) fn sound_page(&mut self, ui: &mut Ui, d: &mut Draft) {
        let osc = self.page == Page::Oscillators;
        let mut section = |ui: &mut Ui, i: usize| {
            let number = i + 1;
            let prefix = if osc { "osc" } else { "filter" };
            let key = |suffix: &str| format!("{prefix}{number}.{suffix}");
            let color = if i == 0 { AQUA } else { LILAC };
            let title = if osc { "OSCILLATOR" } else { "FILTER" };
            card(ui, &format!("{title}  0{number}"), |ui| {
                if osc {
                    self.oscillator_detail_section(ui, d, number, color);
                    ui.horizontal_wrapped(|ui| {
                        contextual_destination_feedback(ui, d, &format!("osc{number}."));
                    });
                } else {
                    let width = ui.available_width();
                    if width < FILTER_RESPONSE_MINIMUM_WIDTH {
                        ui.colored_label(
                            theme::WARNING,
                            format!(
                                "Filter response requires at least {FILTER_RESPONSE_MINIMUM_WIDTH:.0} pt width; host scrolling or expansion is required"
                            ),
                        );
                    } else {
                        let compact = width < FILTER_RESPONSE_COMPACT_WIDTH;
                        let height = filter_response_required_height(compact);
                        let settings = Response::read(d, number);
                        let width_bits = width.to_bits();
                        let height_bits = height.to_bits();
                        let cache_index = number - 1;
                        let cache_current = self.sound.filter_sections[cache_index]
                            .as_ref()
                            .is_some_and(|(previous, cached_width, cached_height, _)| {
                                previous == &settings
                                    && *cached_width == width_bits
                                    && *cached_height == height_bits
                            });
                        let mut load_error = None;
                        if !cache_current {
                            match filter_response_view(d, number, width, height) {
                                Ok(view) => {
                                    self.sound.filter_sections[cache_index] =
                                        Some((settings, width_bits, height_bits, view));
                                }
                                Err(error) => load_error = Some(error),
                            }
                        }
                        let cached_view = self.sound.filter_sections[cache_index]
                            .as_ref()
                            .map(|(_, _, _, view)| view.clone());
                        if let Some(error) = load_error {
                            ui.colored_label(theme::WARNING, format!("Filter response: {error}"));
                        } else if let Some(view) = cached_view {
                            describe(
                                ui.colored_label(theme::TEXT_DIM, &view.status_text),
                                &view.title,
                                &view.accessibility_status,
                            );
                            ui.horizontal_wrapped(|ui| {
                                self.control(ui, d, &view.mode.key, &view.mode.caption);
                                self.control(ui, d, &view.cascade.key, &view.cascade.caption);
                                self.control(ui, d, &view.negative.key, &view.negative.caption);
                            });
                            self.filter_plot(ui, d, number, view.preview.bounds.height, color);
                            ui.colored_label(theme::TEXT_DIM, &view.axis_text);
                            let gain_color = if view.preview.positive_peak_clamped {
                                theme::WARNING
                            } else {
                                theme::TEXT_DIM
                            };
                            describe(
                                ui.colored_label(gain_color, &view.gain_text),
                                &format!("Filter {number} response analysis readout"),
                                "Static small-signal frequency-response analysis feedback. This readout is not draggable; use the frequency-response graph for direct manipulation while the filter is active.",
                            );
                            ui.horizontal_wrapped(|ui| {
                                self.control_sized(
                                    ui,
                                    d,
                                    &view.cutoff.key,
                                    &view.cutoff.caption,
                                    view.cutoff.bounds.width,
                                );
                                self.control_sized(
                                    ui,
                                    d,
                                    &view.resonance.key,
                                    &view.resonance.caption,
                                    view.resonance.bounds.width,
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                self.control(ui, d, &key("drive"), "Drive");
                                self.control(ui, d, &key("vowel"), "Vowel");
                            });
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        contextual_destination_feedback(ui, d, &format!("filter{number}."));
                    });
                }
            });
        };
        if ui.available_width() >= 930. {
            ui.columns(2, |cols| {
                section(&mut cols[0], 0);
                section(&mut cols[1], 1);
            });
        } else {
            section(ui, 0);
            section(ui, 1);
        }
        if osc {
            card(ui, "VOICE  /  ROUTING", |ui| {
                self.voice_detail_section(ui, d);
                destination_feedback(ui, d, "glide.time");
            });
        }
    }

    pub(super) fn filter_plot(
        &mut self,
        ui: &mut Ui,
        d: &mut Draft,
        number: usize,
        height: f32,
        color: Color32,
    ) {
        let i = number - 1;
        let settings = Response::read(d, number);
        let cache = &mut self.sound.filters[i];
        if cache
            .as_ref()
            .is_none_or(|(previous, _)| previous != &settings)
        {
            let curve = settings.curve_analysis();
            *cache = Some((settings, curve));
        }
        let interactive = d
            .value(&format!("filter{number}.mode"))
            .is_some_and(|mode| mode.as_str() != Some("off"));
        let mut plotted = None;
        if let Some((settings, curve)) = cache {
            let response = if interactive {
                plot_interactive(ui, &curve.samples, height, color)
                    .on_hover_cursor(egui::CursorIcon::Grab)
            } else {
                plot(ui, &curve.samples, height, color)
            };
            let help = if interactive {
                "Small-signal frequency response from the canonical Forge filter processor at 48 kHz. Drag horizontally for cutoff and vertically for resonance; Escape cancels the drag."
            } else {
                "Small-signal frequency response from the canonical Forge filter processor at 48 kHz. The response handle is unavailable while the filter is off."
            };
            let response = describe(
                response,
                &format!("Filter {number} frequency response"),
                help,
            );
            let rect = response.rect;
            if let Some(peak_x) = curve.peak_x {
                let index =
                    (peak_x * (curve.samples.len().saturating_sub(1)) as f32).round() as usize;
                let peak_sample = curve
                    .samples
                    .get(index)
                    .copied()
                    .unwrap_or_default()
                    .clamp(-1., 1.);
                let marker_color = if curve.positive_peak_clamped {
                    theme::WARNING
                } else {
                    theme::TEXT_DIM
                };
                ui.painter_at(rect).circle(
                    pos2(
                        rect.left() + rect.width() * peak_x,
                        rect.center().y - peak_sample * height * 0.46,
                    ),
                    3.5,
                    theme::BG,
                    Stroke::new(1.25, marker_color),
                );
            }
            if interactive {
                let handle = filter_handle_layout(settings);
                let center = pos2(
                    rect.left() + rect.width() * handle.x,
                    rect.bottom() - 5. - handle.resonance.clamp(0., 1.) * (rect.height() - 10.),
                );
                ui.painter_at(rect)
                    .circle(center, 4.5, theme::BG, Stroke::new(1.5, color));
                plotted = Some(response);
            }
        }
        if let Some(response) = plotted {
            self.filter_direct(ui, d, number, &response);
        }
    }

    pub(super) fn envelope_plot(
        &mut self,
        ui: &mut Ui,
        d: &mut Draft,
        number: usize,
        height: f32,
        color: Color32,
    ) {
        let i = number - 1;
        let settings = EnvelopeShape::read(d, number);
        let cache = &mut self.sound.envelopes[i];
        if cache
            .as_ref()
            .is_none_or(|(previous, _)| previous != &settings)
        {
            let samples = settings.samples(192);
            *cache = Some((settings, samples));
        }
        let mut plotted = None;
        if let Some((settings, samples)) = cache {
            let response = describe(
                plot_positive_interactive(ui, samples, height, color)
                    .on_hover_cursor(egui::CursorIcon::Grab),
                &format!("Envelope {number} preview"),
                "Gate-on, hold and release preview rendered through the canonical Forge envelope processor. Drag a junction horizontally for time and the decay junction vertically for sustain; Escape cancels the drag.",
            );
            let rect = response.rect;
            let painter = ui.painter_at(rect);
            let total = settings.preview_total_seconds().max(f32::EPSILON);
            let sustain_start = ((settings.attack_s + settings.decay_s) / total).clamp(0., 1.);
            let sustain_end =
                ((settings.attack_s + settings.decay_s + EnvelopeShape::PREVIEW_HOLD_S) / total)
                    .clamp(0., 1.);
            if sustain_end > sustain_start {
                let sustain_rect = egui::Rect::from_min_max(
                    pos2(rect.left() + rect.width() * sustain_start, rect.top() + 3.),
                    pos2(rect.left() + rect.width() * sustain_end, rect.bottom() - 3.),
                );
                painter.rect_filled(sustain_rect, 3., color.gamma_multiply(0.075));
                painter.rect_stroke(
                    sustain_rect,
                    3.,
                    Stroke::new(1., color.gamma_multiply(0.22)),
                    egui::StrokeKind::Inside,
                );
            }
            let gate_x = rect.left() + rect.width() * sustain_end;
            painter.line_segment(
                [
                    pos2(gate_x, rect.top() + 3.),
                    pos2(gate_x, rect.bottom() - 3.),
                ],
                Stroke::new(1., LILAC.gamma_multiply(0.55)),
            );
            for item in envelope_handle_layout(settings) {
                painter.circle(
                    pos2(
                        rect.left() + rect.width() * item.x,
                        rect.bottom() - 5. - item.level.clamp(0., 1.) * (rect.height() - 10.),
                    ),
                    4.,
                    theme::BG,
                    Stroke::new(1.5, color),
                );
            }
            plotted = Some((response, settings.clone()));
        }
        if let Some((response, settings)) = plotted {
            self.envelope_direct(ui, d, number, &response, &settings);
        }
    }
}

#[cfg(test)]
#[test]
fn filter_panels_follow_their_own_mode_and_cutoff() {
    use crate::vm::forge::Target;
    use rizz_core::{DeviceId, TrackId};

    let draft = Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        json!({"version":1,"set":{"filter1.mode":"low","filter1.cutoff":0.5,
                                  "filter2.mode":"high","filter2.cutoff":0.25}}),
    )
    .unwrap();
    let editor = Editor {
        page: Page::Filter,
        ..Editor::default()
    };
    let mut h = egui_kittest::Harness::builder()
        .with_size(vec2(1280., 720.))
        .with_context_setup(theme::install)
        .build_ui_state(
            |ui, (e, d): &mut (Editor, Draft)| e.sound_page(ui, d),
            (editor, draft),
        );
    let curve = |e: &Editor, i: usize| e.sound.filters[i].as_ref().unwrap().1.clone();
    h.run_steps(2);
    let low = curve(&h.state().0, 0);
    let high = curve(&h.state().0, 1);
    assert!(low.samples[0] > low.samples[127] && high.samples[0] < high.samples[127]);
    h.state_mut().1.set_plain("filter1.cutoff", 4000.).unwrap();
    h.run_steps(2);
    let moved = curve(&h.state().0, 0);
    assert_ne!(moved, low);
    assert_eq!(curve(&h.state().0, 1), high);
    h.state_mut().1.set_plain("filter2.cutoff", 900.).unwrap();
    h.run_steps(2);
    assert_eq!(curve(&h.state().0, 0), moved);
    assert_ne!(curve(&h.state().0, 1), high);
}
