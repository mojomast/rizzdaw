use super::{Editor, describe};
use crate::theme::{
    self,
    signal::{AQUA, LILAC},
};
use crate::vm::forge::peak::{
    ClippingHoldState, PEAK_INDICATOR_COMPACT_WIDTH, PEAK_INDICATOR_MINIMUM_WIDTH,
    PeakIndicatorStatus, peak_indicator_required_height, peak_indicator_view,
};
use egui::{Align2, RichText, Stroke, Ui, pos2, vec2};

fn logical_rect(origin: egui::Pos2, logical: crate::vm::forge::control::LogicalRect) -> egui::Rect {
    egui::Rect::from_min_size(
        origin + vec2(logical.x, logical.y),
        vec2(logical.width, logical.height),
    )
}

fn describe_wrapped(
    response: egui::Response,
    label: &str,
    help: &str,
    width: f32,
) -> egui::Response {
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_label(label);
        node.set_description(help);
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.on_hover_ui(|ui| {
        ui.set_max_width(width);
        ui.label(help);
    })
}

fn clipping_color(state: ClippingHoldState) -> egui::Color32 {
    match state {
        ClippingHoldState::Unavailable => theme::TEXT_DIM,
        ClippingHoldState::Idle => theme::SUCCESS,
        ClippingHoldState::Clipping => theme::DANGER,
    }
}

fn status_color(status: PeakIndicatorStatus) -> egui::Color32 {
    match status {
        PeakIndicatorStatus::Unavailable => theme::TEXT_DIM,
        PeakIndicatorStatus::WithinFullScale => theme::SUCCESS,
        PeakIndicatorStatus::AtFullScale => theme::WARNING,
        PeakIndicatorStatus::OverFullScale => theme::DANGER,
    }
}

impl Editor {
    pub(super) fn output_peak_section(&mut self, ui: &mut Ui) {
        let width = ui.available_width().min(ui.clip_rect().width());
        if width < PEAK_INDICATOR_MINIMUM_WIDTH {
            ui.colored_label(
                theme::WARNING,
                format!(
                    "Measured output peak requires at least {PEAK_INDICATOR_MINIMUM_WIDTH:.0} pt width; host scrolling or expansion is required"
                ),
            );
            return;
        }
        let compact = width < PEAK_INDICATOR_COMPACT_WIDTH;
        let height = peak_indicator_required_height(compact);
        let view = match peak_indicator_view(&self.output_peaks, width, height) {
            Ok(view) => view,
            Err(error) => {
                ui.colored_label(theme::WARNING, format!("Measured output peak: {error}"));
                return;
            }
        };
        let (outer, response) = ui.allocate_exact_size(
            vec2(view.frame.width, view.frame.required_height),
            egui::Sense::hover(),
        );
        describe(
            response,
            &view.accessibility_label,
            &view.accessibility_help,
        );
        let painter = ui.painter_at(outer);
        painter.rect_filled(outer, 9., theme::PANEL);
        painter.rect_stroke(
            outer,
            9.,
            Stroke::new(1., theme::STROKE),
            egui::StrokeKind::Inside,
        );

        let title_rect = logical_rect(outer.min, view.frame.title_bounds);
        painter.text(
            title_rect.left_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            "OUTPUT / MEASURED PEAK",
            theme::medium(11.),
            AQUA,
        );
        let clip_rect = logical_rect(outer.min, view.frame.clip_bounds);
        let clip_color = clipping_color(view.clipping);
        let clip_pill = clip_rect.shrink2(vec2(0., 2.));
        painter.rect_filled(clip_pill, 7., clip_color.gamma_multiply(0.13));
        painter.rect_stroke(
            clip_pill,
            7.,
            Stroke::new(1., clip_color.gamma_multiply(0.52)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            clip_pill.center(),
            Align2::CENTER_CENTER,
            view.clipping_text,
            theme::medium(9.5),
            clip_color,
        );

        let status_rect = logical_rect(outer.min, view.frame.status_bounds);
        painter.text(
            status_rect.left_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            &view.status_text,
            theme::medium(11.),
            status_color(view.status),
        );

        let meter_rect = logical_rect(outer.min, view.frame.meter_bounds).shrink2(vec2(10., 0.));
        painter.rect_filled(meter_rect, 6., theme::BG);
        painter.rect_stroke(
            meter_rect,
            6.,
            Stroke::new(1., theme::STROKE),
            egui::StrokeKind::Inside,
        );
        let full_x = meter_rect.left() + meter_rect.width() * view.full_scale_position;
        painter.vline(
            full_x,
            meter_rect.y_range(),
            Stroke::new(1., theme::WARNING.gamma_multiply(0.65)),
        );
        if view.status != PeakIndicatorStatus::Unavailable {
            let lane_gap = if compact { 5. } else { 4. };
            let lane_height = ((meter_rect.height() - lane_gap - 8.) * 0.5).max(3.);
            let top = meter_rect.top() + 4.;
            let lanes = [
                (
                    top,
                    view.current_left_position,
                    AQUA,
                    view.current_left_true_position,
                    view.held_left_true_position,
                ),
                (
                    top + lane_height + lane_gap,
                    view.current_right_position,
                    LILAC,
                    view.current_right_true_position,
                    view.held_right_true_position,
                ),
            ];
            let true_color = status_color(view.true_peak_status);
            for (lane_top, position, color, current_true, held_true) in lanes {
                let lane = egui::Rect::from_min_size(
                    pos2(meter_rect.left() + 3., lane_top),
                    vec2((meter_rect.width() - 6.).max(1.), lane_height),
                );
                painter.rect_filled(lane, 3., theme::RAISED);
                let fill_width = lane.width() * position.clamp(0., 1.);
                if fill_width > 0. {
                    painter.rect_filled(
                        egui::Rect::from_min_size(lane.min, vec2(fill_width, lane.height())),
                        3.,
                        color.gamma_multiply(
                            if view.status == PeakIndicatorStatus::OverFullScale {
                                0.95
                            } else {
                                0.58
                            },
                        ),
                    );
                }
                let lane_center_y = lane.center().y;
                if view.held_true_peak_available {
                    let x = meter_rect.left() + meter_rect.width() * held_true.clamp(0., 1.);
                    let radius = 4.;
                    let points = vec![
                        pos2(x, lane_center_y - radius),
                        pos2(x + radius, lane_center_y),
                        pos2(x, lane_center_y + radius),
                        pos2(x - radius, lane_center_y),
                    ];
                    painter.add(egui::Shape::closed_line(
                        points,
                        Stroke::new(1.2, true_color),
                    ));
                }
                if view.current_true_peak_available {
                    let x = meter_rect.left() + meter_rect.width() * current_true.clamp(0., 1.);
                    let radius = 2.4;
                    let points = vec![
                        pos2(x, lane_center_y - radius),
                        pos2(x + radius, lane_center_y),
                        pos2(x, lane_center_y + radius),
                        pos2(x - radius, lane_center_y),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        points,
                        true_color.gamma_multiply(0.9),
                        Stroke::NONE,
                    ));
                }
            }
            let left_held_x = meter_rect.left() + meter_rect.width() * view.held_left_position;
            let right_held_x = meter_rect.left() + meter_rect.width() * view.held_right_position;
            let held_color = status_color(view.status);
            painter.vline(
                left_held_x,
                meter_rect.y_range(),
                Stroke::new(1.5, held_color),
            );
            painter.vline(
                right_held_x,
                meter_rect.y_range(),
                Stroke::new(1.5, held_color),
            );
        }

        let value_rect = logical_rect(outer.min, view.frame.value_bounds);
        painter.text(
            value_rect.left_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            &view.value_text,
            theme::mono(10.),
            theme::TEXT,
        );
        let true_value_rect = logical_rect(outer.min, view.frame.true_value_bounds);
        painter.text(
            true_value_rect.left_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            &view.true_value_text,
            theme::mono(10.),
            status_color(view.true_peak_status),
        );
        let reset_rect = logical_rect(outer.min, view.reset.bounds);
        let reset_response = ui
            .scope_builder(
                egui::UiBuilder::new().max_rect(reset_rect).layout(
                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                ),
                |ui| {
                    let response = ui.add_enabled(
                        view.reset.enabled,
                        egui::Button::new(RichText::new(view.reset.label).size(11.)),
                    );
                    describe_wrapped(
                        response,
                        view.reset.accessibility_label,
                        view.reset.accessibility_help,
                        260.,
                    )
                },
            )
            .inner;
        if reset_response.clicked() {
            self.output_peaks.reset_held();
            ui.ctx().request_repaint();
        }
    }
}
