//! egui rendering adapter for the shared Forge scalar-control contract.
use super::describe;
use crate::theme::{
    self, ACCENT_A, BG, RAISED, STROKE, TEXT, TEXT_DIM, lerp_color, paint_gradient_polyline,
};
use crate::vm::forge::{
    Draft,
    control::{
        self, Gesture, LogicalPoint, LogicalRect, ROTARY_CONTROL_MINIMUM_SIZE, Role, ScalarControl,
        ScalarGestureVisualState, ScalarSnapshot, rotary_control_begin, rotary_control_drag_begin,
        rotary_control_drag_input, rotary_control_layout, rotary_control_reset,
        rotary_control_step, rotary_control_type, rotary_control_view, rotary_input_modifiers,
    },
    modulation::ModulationTravel,
};
use crate::widgets::knob::{fixed_travel_position, paint_range, wheel};
use crate::widgets::value_field::{
    ExactEntryOutcome, begin_exact_entry, entry_with, entry_with_retry, exact_entry_active,
};
use crate::widgets::{InteractState, lock_arrows};
use egui::{
    Align2, Color32, DragValue, Event, EventFilter, Key, PointerButton, Pos2, Response, Slider, Ui,
    pos2, vec2,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScalarChange {
    /// No scalar gesture was received in this frame.
    Idle,
    /// A scalar gesture was received, but the canonical wire value is unchanged.
    Unchanged,
    /// The canonical wire value changed.
    Changed,
}

pub struct ScalarOutcome {
    pub response: Response,
    pub error: Option<String>,
    /// Cancellation after a rejected exact entry ended transient input feedback.
    pub clear_error: bool,
    /// Canonical draft result of the scalar gesture processed in this frame.
    pub canonical_change: ScalarChange,
}

#[derive(Clone, Copy, Default)]
struct KeyInput {
    horizontal: f64,
    vertical: f64,
    reset: bool,
    modified_horizontal: bool,
}

fn key_input(ui: &Ui) -> KeyInput {
    ui.input(|input| {
        let mut keys = KeyInput::default();
        for event in &input.raw.events {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let rotary_modifiers = rotary_modifiers(*modifiers);
            if rotary_modifiers.host_reserved {
                if matches!(key, Key::ArrowLeft | Key::ArrowRight) {
                    keys.modified_horizontal = true;
                }
                continue;
            }
            let amount = if rotary_modifiers.fine { 0.1 } else { 1. };
            match key {
                Key::ArrowRight => keys.horizontal += amount,
                Key::ArrowLeft => keys.horizontal -= amount,
                Key::ArrowUp => keys.vertical += amount,
                Key::ArrowDown => keys.vertical -= amount,
                Key::Home | Key::Delete => keys.reset = true,
                _ => (),
            }
        }
        keys
    })
}

fn rotary_modifiers(modifiers: egui::Modifiers) -> control::RotaryInputModifiers {
    rotary_input_modifiers(
        modifiers.shift,
        modifiers.ctrl,
        modifiers.alt,
        modifiers.command || modifiers.mac_cmd,
    )
}

fn text_input(ui: &Ui) -> bool {
    ui.input(|input| {
        input
            .raw
            .events
            .iter()
            .any(|event| matches!(event, Event::Text(_)))
    })
}

fn primary_press_in(ui: &Ui, rect: egui::Rect) -> Option<Pos2> {
    ui.input(|input| {
        input.raw.events.iter().find_map(|event| match event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                ..
            } if rect.contains(*pos) => Some(*pos),
            _ => None,
        })
    })
}

fn primary_release(ui: &Ui) -> Option<Pos2> {
    ui.input(|input| {
        input.raw.events.iter().find_map(|event| match event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                ..
            } => Some(*pos),
            _ => None,
        })
    })
}

fn rail_double_clicked(ui: &Ui, response: &Response, rail_width: f32) -> bool {
    ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary))
        && ui.input(|i| i.pointer.latest_pos()).is_some_and(|pos| {
            response.rect.contains(pos) && pos.x <= response.rect.left() + rail_width
        })
}

fn accesskit_steps(ui: &Ui, id: egui::Id) -> f64 {
    ui.input(|input| {
        use egui::accesskit::Action;
        input.num_accesskit_action_requests(id, Action::Increment) as f64
            - input.num_accesskit_action_requests(id, Action::Decrement) as f64
    })
}

fn accesskit_set_value_requested(ui: &Ui, id: egui::Id) -> bool {
    ui.input(|input| {
        input
            .accesskit_action_requests(id, egui::accesskit::Action::SetValue)
            .next()
            .is_some()
    })
}

/// Render one continuous canonical Forge parameter as a normalized-position
/// slider while displaying and parsing physical units through the descriptor.
/// The returned response is host-independent; Apply, undo and automation
/// gestures remain with the embedding adapter.
pub fn scalar_slider(
    ui: &mut Ui,
    draft: &mut Draft,
    key: &str,
    caption: &str,
) -> Option<ScalarOutcome> {
    scalar_slider_with_travel(ui, draft, key, caption, None)
}

/// Render [`scalar_slider`] with optional canonical normalized modulation
/// travel bounds painted as a noninteractive strip across the rail.
pub fn scalar_slider_with_travel(
    ui: &mut Ui,
    draft: &mut Draft,
    key: &str,
    caption: &str,
    travel: Option<ModulationTravel>,
) -> Option<ScalarOutcome> {
    let control = ScalarControl::bind(draft, key)?;
    if control.role() != Role::Slider {
        return None;
    }
    let descriptor = control.descriptor();
    let mut x = control.normalized();
    let previous_width = ui.spacing().slider_width;
    let available = ui.available_width();
    let compact = available < 280.;
    let rail_width = if compact {
        (available - 96.).clamp(64., 160.)
    } else {
        (available - 180.).clamp(160., 420.)
    };
    ui.spacing_mut().slider_width = rail_width;
    let keys = key_input(ui);
    let text_edited = text_input(ui);
    let inner = ui.horizontal(|ui| {
        let rail = ui.add(
            Slider::new(&mut x, 0.0..=1.0)
                .show_value(false)
                .trailing_fill(true),
        );
        let value = ui.add(
            DragValue::new(&mut x)
                .speed(0.01)
                .range(0.0..=1.0)
                .custom_formatter(move |n, _| {
                    let wire = control::wire(descriptor, n);
                    control::readout(descriptor, &wire)
                })
                .custom_parser(move |text| {
                    control::parse(descriptor, text)
                        .ok()
                        .and_then(|wire| control::position(descriptor, &wire))
                }),
        );
        let caption = (!compact).then(|| ui.label(caption));
        (rail, value, caption)
    });
    ui.spacing_mut().slider_width = previous_width;

    let (rail_response, value_response, caption_response) = inner.inner;
    let static_help = control.accessibility_help();
    let travel_help;
    let help = if let Some(travel) = travel {
        travel_help = format!(
            "{} Potential modulation travel spans {:.0}%–{:.0}% of normalized control travel around a {:.0}% base; it is a static depth bound, not live playback.",
            static_help,
            travel.low * 100.,
            travel.high * 100.,
            travel.base * 100.,
        );
        travel_help.as_str()
    } else {
        static_help
    };
    let rail_response = describe(rail_response, &control.accessibility_label(caption), help);
    ui.ctx()
        .accesskit_node_builder(rail_response.id, |builder| {
            builder.set_numeric_value_step(control.normalized_step());
        });
    if let Some(travel) = travel {
        let rect = rail_response.rect.shrink2(egui::vec2(3., 0.));
        let x = |position: f64| rect.left() + rect.width() * position.clamp(0., 1.) as f32;
        let y = rect.bottom() - 2.5;
        let painter = ui.painter();
        if travel.high - travel.low > f64::EPSILON {
            painter.line_segment(
                [pos2(x(travel.low), y), pos2(x(travel.high), y)],
                egui::Stroke::new(3., crate::theme::signal::LILAC.gamma_multiply(0.62)),
            );
        } else if let Some(fixed) = fixed_travel_position(travel.low, travel.base, travel.high) {
            painter.circle_stroke(
                pos2(x(fixed), y),
                3.2,
                egui::Stroke::new(1.5, crate::theme::signal::LILAC.gamma_multiply(0.82)),
            );
        }
        painter.circle_filled(pos2(x(travel.base), y), 2.2, egui::Color32::WHITE);
    }
    let value_response = describe(
        value_response,
        &format!("{caption} value · {}", control.key()),
        help,
    );
    let mut response = rail_response.clone().union(value_response.clone());
    if let Some(caption_response) = caption_response {
        response = response.union(caption_response);
    }

    if rail_response.drag_started()
        || (rail_response.hovered() && primary_press_in(ui, rail_response.rect).is_some())
    {
        ui.memory_mut(|memory| memory.request_focus(rail_response.id));
    }

    let rail_focused = rail_response.has_focus();
    let editing_value = value_response.has_focus();
    if rail_focused {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                rail_response.id,
                EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
    }

    // Egui's unstepped keyboard/accesskit increments depend on rail geometry,
    // while its step grid would snap continuous and typed values. Translate
    // step gestures after layout instead, keeping the canonical draft continuous.
    let key_delta = if editing_value {
        keys.vertical
    } else if rail_focused {
        keys.horizontal + keys.vertical
    } else {
        0.
    };
    let accesskit_delta =
        accesskit_steps(ui, rail_response.id) + accesskit_steps(ui, value_response.id);
    let accesskit_value_edited = accesskit_set_value_requested(ui, rail_response.id)
        || accesskit_set_value_requested(ui, value_response.id);
    let step_delta = key_delta + accesskit_delta;

    // Horizontal egui slider keys ignore keyboard modifiers internally. Do not
    // mistake their geometry-sized movement for a canonical direct edit when
    // the shared contract deliberately leaves modified arrows to the host.
    let ignore_internal_key_edit = rail_focused && keys.modified_horizontal;

    let mut error = None;
    let mut change = ScalarChange::Idle;
    let gesture = if rail_double_clicked(ui, &response, rail_width) || (rail_focused && keys.reset)
    {
        Some(Gesture::Reset)
    } else if step_delta != 0. {
        Some(Gesture::Step(step_delta))
    } else if (response.changed() && !ignore_internal_key_edit)
        || (editing_value && text_edited)
        || accesskit_value_edited
    {
        Some(Gesture::SetPosition(x))
    } else {
        None
    };
    if let Some(gesture) = gesture {
        match control.apply(draft, gesture) {
            Ok(true) => change = ScalarChange::Changed,
            Ok(false) => change = ScalarChange::Unchanged,
            Err(message) => {
                change = ScalarChange::Unchanged;
                error = Some(message);
            }
        }
    }
    Some(ScalarOutcome {
        response,
        error,
        clear_error: false,
        canonical_change: change,
    })
}

fn egui_point(point: LogicalPoint) -> Pos2 {
    pos2(point.x, point.y)
}

fn egui_rect(rect: LogicalRect) -> egui::Rect {
    egui::Rect::from_min_size(pos2(rect.x, rect.y), vec2(rect.width, rect.height))
}

fn logical_rect(rect: egui::Rect) -> LogicalRect {
    LogicalRect::new(rect.left(), rect.top(), rect.width(), rect.height())
}

fn rotary_one_shot(
    draft: &mut Draft,
    key: &str,
    mutate: impl FnOnce(&mut control::ScalarTransaction, &mut Draft) -> Result<bool, String>,
) -> Result<ScalarChange, String> {
    let mut transaction =
        rotary_control_begin(draft, key).ok_or(format!("Missing Forge {key} transaction"))?;
    mutate(&mut transaction, draft)?;
    match transaction.commit(draft)? {
        control::ScalarGestureEnd::Commit { changed: true } => Ok(ScalarChange::Changed),
        control::ScalarGestureEnd::Commit { changed: false } => Ok(ScalarChange::Unchanged),
        control::ScalarGestureEnd::Cancel { .. } => Ok(ScalarChange::Unchanged),
    }
}

fn scalar_one_shot(
    draft: &mut Draft,
    key: &str,
    mutate: impl FnOnce(&mut control::ScalarTransaction, &mut Draft) -> Result<bool, String>,
) -> Result<ScalarChange, String> {
    let mut transaction = control::ScalarTransaction::begin(draft, key)
        .ok_or(format!("Missing Forge {key} transaction"))?;
    mutate(&mut transaction, draft)?;
    match transaction.commit(draft)? {
        control::ScalarGestureEnd::Commit { changed: true } => Ok(ScalarChange::Changed),
        control::ScalarGestureEnd::Commit { changed: false } => Ok(ScalarChange::Unchanged),
        control::ScalarGestureEnd::Cancel { .. } => Ok(ScalarChange::Unchanged),
    }
}

/// Render one canonical integer scalar as a compact stepper with exact entry,
/// keyboard/accesskit steps and reset routed through `ScalarTransaction`.
/// Discrete controls commit one-shot gestures immediately; there is no active
/// drag transaction to cancel. Hosts still own focus chrome and publication.
pub fn integer_stepper(
    ui: &mut Ui,
    draft: &mut Draft,
    key: &str,
    caption: &str,
    width: f32,
    height: f32,
) -> Option<ScalarOutcome> {
    let control = ScalarControl::bind(draft, key)?;
    if !matches!(
        control.descriptor().taper,
        rizz_dsp::forge::params::Taper::Integer
    ) {
        return None;
    }
    let width = width.max(ROTARY_CONTROL_MINIMUM_SIZE.width);
    let height = height.max(ROTARY_CONTROL_MINIMUM_SIZE.height);
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    let id = response.id;
    let caption_height = 20.;
    let caption_rect = egui::Rect::from_min_size(rect.left_top(), vec2(width, caption_height));
    let body_rect = egui::Rect::from_min_size(
        pos2(rect.left(), caption_rect.bottom()),
        vec2(width, (height - caption_height).max(32.)),
    );
    let mut error = None;
    let mut change = ScalarChange::Idle;
    let exact_active = exact_entry_active(ui, id);
    let mutation_enabled = ui.is_enabled();

    if mutation_enabled && !exact_active {
        let (right, left, up, down, reset_key, enter_key, host_modified, command_click) =
            ui.input(|input| {
                (
                    input.key_pressed(Key::ArrowRight),
                    input.key_pressed(Key::ArrowLeft),
                    input.key_pressed(Key::ArrowUp),
                    input.key_pressed(Key::ArrowDown),
                    input.key_pressed(Key::Home) || input.key_pressed(Key::Delete),
                    input.key_pressed(Key::Enter),
                    rotary_modifiers(input.modifiers).host_reserved,
                    input.modifiers.command,
                )
            });
        let mut step_delta = accesskit_steps(ui, id);
        step_delta += f64::from(wheel(ui, &response));
        if response.has_focus() {
            lock_arrows(ui, id);
            if !host_modified {
                step_delta += f64::from(right as i8 + up as i8);
                step_delta -= f64::from(left as i8 + down as i8);
            }
            if enter_key {
                let plain = control.value().as_u64().unwrap_or_default() as f64;
                begin_exact_entry(ui, id, plain, 3);
                ui.ctx().request_repaint();
            }
        }
        let step_direction = |pos: egui::Pos2| {
            if !body_rect.contains(pos) {
                0.
            } else {
                let zone = (body_rect.height() * 0.28).min(24.);
                if pos.y <= body_rect.top() + zone {
                    1.
                } else if pos.y >= body_rect.bottom() - zone {
                    -1.
                } else {
                    0.
                }
            }
        };
        let click_pos = response.interact_pointer_pos();
        if response.clicked() || response.double_clicked() {
            ui.memory_mut(|memory| memory.request_focus(id));
            if command_click {
                let plain = control.value().as_u64().unwrap_or_default() as f64;
                begin_exact_entry(ui, id, plain, 3);
                ui.ctx().request_repaint();
            } else if !host_modified && let Some(pos) = click_pos {
                step_delta += step_direction(pos);
            }
        }

        let accesskit_positions: Vec<f64> = ui.input(|input| {
            use egui::accesskit::{Action, ActionData};
            input
                .accesskit_action_requests(id, Action::SetValue)
                .filter_map(|request| match request.data {
                    Some(ActionData::NumericValue(value)) => Some(value),
                    _ => None,
                })
                .collect()
        });
        let double_click_reset =
            response.double_clicked() && click_pos.is_none_or(|pos| step_direction(pos) == 0.);
        if !host_modified && (double_click_reset || (response.has_focus() && reset_key)) {
            match scalar_one_shot(draft, key, |transaction, draft| {
                transaction.change(draft, Gesture::Reset)
            }) {
                Ok(next) => change = next,
                Err(message) => error = Some(message),
            }
        } else if step_delta != 0. {
            match scalar_one_shot(draft, key, |transaction, draft| {
                transaction.change(draft, Gesture::Step(step_delta))
            }) {
                Ok(next) => change = next,
                Err(message) => error = Some(message),
            }
        } else if let Some(position) = accesskit_positions.last().copied() {
            match scalar_one_shot(draft, key, |transaction, draft| {
                transaction.change(draft, Gesture::SetPosition(position))
            }) {
                Ok(next) => change = next,
                Err(message) => error = Some(message),
            }
        }
    }

    let control = ScalarControl::bind(draft, key)?;
    let label = format!("{caption} · {key}");
    let help = control.accessibility_help().to_owned();
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::slider(true, control.normalized(), &label);
        info.current_text_value = Some(control.readout());
        info
    });
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_numeric_value_step(control.normalized_step());
        node.set_min_numeric_value(0.);
        node.set_max_numeric_value(1.);
    });
    response = describe(response, &label, &help);

    if ui.is_rect_visible(rect) {
        let state = InteractState::new(ui, &response, true);
        let painter = ui.painter();
        painter.rect(
            body_rect.shrink(1.),
            8.,
            lerp_color(RAISED, TEXT, 0.04 + 0.05 * state.hover),
            egui::Stroke::new(1., lerp_color(STROKE, ACCENT_A, 0.5 * state.hover)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            body_rect.center(),
            Align2::CENTER_CENTER,
            control.readout(),
            theme::mono(17.),
            TEXT,
        );
        let arrow_color = lerp_color(TEXT_DIM, TEXT, state.hover);
        let center_x = body_rect.center().x;
        let top_y = body_rect.top() + 10.;
        let bottom_y = body_rect.bottom() - 10.;
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(center_x, top_y - 3.),
                pos2(center_x - 5., top_y + 3.),
                pos2(center_x + 5., top_y + 3.),
            ],
            arrow_color,
            egui::Stroke::NONE,
        ));
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(center_x, bottom_y + 3.),
                pos2(center_x - 5., bottom_y - 3.),
                pos2(center_x + 5., bottom_y - 3.),
            ],
            arrow_color,
            egui::Stroke::NONE,
        ));
        painter.text(
            caption_rect.center(),
            Align2::CENTER_CENTER,
            caption,
            theme::medium(11.),
            TEXT_DIM,
        );
        if response.has_focus() {
            theme::paint_focus_ring(painter, rect, 8);
        }
    }

    if mutation_enabled && exact_active {
        let entry_rect =
            egui::Rect::from_center_size(body_rect.center(), vec2(body_rect.width().max(56.), 24.));
        let mut typed_text = String::new();
        if entry_with(ui, id, entry_rect, &(0.0..=1.0), |text| {
            typed_text = text.to_owned();
            control::parse(control.descriptor(), text)
                .ok()
                .and_then(|wire| control::position(control.descriptor(), &wire))
        })
        .is_some()
        {
            match scalar_one_shot(draft, key, |transaction, draft| {
                transaction.change(draft, Gesture::Type(typed_text.clone()))
            }) {
                Ok(next) => change = next,
                Err(message) => error = Some(message),
            }
        }
    }

    Some(ScalarOutcome {
        response,
        error,
        clear_error: false,
        canonical_change: change,
    })
}

fn active_transaction_error(
    active: &mut Option<control::ScalarTransaction>,
    draft: &mut Draft,
    message: String,
) -> String {
    if let Some(transaction) = active.take() {
        let _ = transaction.cancel(draft);
    }
    message
}

fn paint_rotary_scalar(
    ui: &Ui,
    response: &Response,
    view: &control::RotaryControlView,
    exact_entry_active: bool,
) {
    if !ui.is_rect_visible(response.rect) {
        return;
    }
    let state = InteractState::new(ui, response, true);
    let painter = ui.painter();
    let points = |arc: &control::ArcGeometry| -> Vec<Pos2> {
        arc.points.iter().copied().map(egui_point).collect()
    };
    painter.add(egui::Shape::line(
        points(&view.paint.track_arc),
        egui::Stroke::new(view.paint.track_arc.line_width, lerp_color(BG, STROKE, 1.)),
    ));
    if let Some(value_arc) = &view.paint.value_arc {
        paint_gradient_polyline(painter, &points(value_arc), value_arc.line_width, 1.);
    }
    painter.circle_filled(
        egui_point(view.paint.shadow.center),
        view.paint.shadow.radius,
        Color32::from_black_alpha(90),
    );
    let fill = lerp_color(
        RAISED,
        TEXT,
        0.04 + 0.05 * state.hover + if state.pressed { 0.05 } else { 0. },
    );
    painter.circle(
        egui_point(view.paint.body.center),
        view.paint.body.radius,
        fill,
        egui::Stroke::new(1., lerp_color(STROKE, ACCENT_A, 0.5 * state.hover)),
    );
    painter.line_segment(
        [
            egui_point(view.paint.indicator.start),
            egui_point(view.paint.indicator.end),
        ],
        egui::Stroke::new(view.paint.indicator.width, TEXT),
    );
    painter.text(
        egui_point(view.text.caption_position),
        Align2::CENTER_TOP,
        &view.text.caption,
        theme::medium(view.text.caption_font_size),
        TEXT_DIM,
    );
    if !exact_entry_active {
        painter.text(
            egui_point(view.text.value_position),
            Align2::CENTER_CENTER,
            &view.text.value,
            theme::mono(view.text.value_font_size),
            TEXT,
        );
    }
    if let Some(focus) = view.paint.focus_rect {
        theme::paint_focus_ring(
            painter,
            egui_rect(focus),
            (view.layout.diameter * 0.5) as u8,
        );
    }
}

/// Render one continuous production rotary scalar control through the shared
/// host-neutral view and canonical transaction reducers. Active drag state is
/// owned by the embedding editor so cancellation and host invalidation survive
/// across frames. Discrete controls return `None` and must use another widget.
pub fn rotary_control(
    ui: &mut Ui,
    draft: &mut Draft,
    key: &str,
    diameter: f32,
    active: &mut Option<control::ScalarTransaction>,
) -> Option<ScalarOutcome> {
    let control = ScalarControl::bind(draft, key)?;
    let descriptor = control.descriptor();
    if !matches!(
        descriptor.taper,
        rizz_dsp::forge::params::Taper::Linear | rizz_dsp::forge::params::Taper::Log
    ) {
        return None;
    }
    let diameter = diameter.max(ROTARY_CONTROL_MINIMUM_SIZE.width);
    let size = vec2(diameter, diameter + 34.);
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    ui.data_mut(|data| {
        data.insert_persisted(
            egui::Id::unique(("forge-playable-rotary-id", key)),
            response.id,
        )
    });
    let bounds = logical_rect(rect);
    let layout = rotary_control_layout(bounds).ok()?;
    let id = response.id;
    let mut error = None;
    let mut clear_error = false;
    let mut change = ScalarChange::Idle;

    if let Some(transaction) = active.as_ref()
        && let Err(message) = transaction.validate(draft)
    {
        *active = None;
        error = Some(format!("Forge {key} gesture invalidated: {message}"));
    }

    let exact_active = exact_entry_active(ui, id);
    if exact_active {
        let readout = egui_rect(layout.readout_rect);
        let entry_rect = egui::Rect::from_center_size(
            readout.center(),
            vec2(readout.width().max(96.), readout.height()),
        );
        let mut typed_text = String::new();
        match entry_with_retry(ui, id, entry_rect, &(0.0..=1.0), |text| {
            typed_text = text.to_owned();
            control::parse(descriptor, text)
                .ok()
                .and_then(|wire| control::position(descriptor, &wire))
        }) {
            outcome @ (ExactEntryOutcome::Commit(_) | ExactEntryOutcome::CommitInvalid(_)) => {
                clear_error = matches!(outcome, ExactEntryOutcome::CommitInvalid(_));
                match rotary_one_shot(draft, key, |transaction, draft| {
                    rotary_control_type(transaction, draft, &typed_text)
                }) {
                    Ok(next) => change = next,
                    Err(message) => error = Some(message),
                }
            }
            ExactEntryOutcome::Invalid => {
                error = Some(
                    control::parse(descriptor, &typed_text)
                        .err()
                        .unwrap_or_else(|| format!("Enter a valid value for {key}")),
                );
            }
            ExactEntryOutcome::CancelledInvalid => clear_error = true,
            ExactEntryOutcome::Open | ExactEntryOutcome::Cancelled => {}
        }
    } else {
        let cancel_key = id.with("cancelled_drag");
        let drag_cancelled = ui
            .data_mut(|data| data.get_persisted::<bool>(cancel_key))
            .unwrap_or(false);
        let host_pointer_modified =
            ui.input(|input| rotary_modifiers(input.modifiers).host_reserved);
        let drag_state_key = id.with("rotary-drag-continuity");
        if response.drag_started() {
            if host_pointer_modified {
                ui.data_mut(|data| data.insert_persisted(cancel_key, true));
            } else if !drag_cancelled {
                *active = rotary_control_begin(draft, key);
                if let Some(transaction) = active.as_ref() {
                    let modifiers = ui.input(|input| rotary_modifiers(input.modifiers));
                    ui.data_mut(|data| {
                        data.insert_temp(
                            drag_state_key,
                            rotary_control_drag_begin(transaction, modifiers),
                        )
                    });
                }
                ui.memory_mut(|memory| memory.request_focus(id));
            }
        }
        if response.dragged()
            && !drag_cancelled
            && let (Some(transaction), Some(delta)) = (active.as_mut(), response.total_drag_delta())
        {
            let modifiers = ui.input(|input| rotary_modifiers(input.modifiers));
            let mut drag = ui
                .data_mut(|data| data.get_temp(drag_state_key))
                .unwrap_or_else(|| rotary_control_drag_begin(transaction, modifiers));
            match rotary_control_drag_input(
                &mut drag,
                transaction,
                draft,
                delta.x,
                delta.y,
                modifiers,
            ) {
                Ok(true) => change = ScalarChange::Changed,
                Ok(false) => change = ScalarChange::Unchanged,
                Err(message) => {
                    error = Some(active_transaction_error(active, draft, message));
                }
            }
            ui.data_mut(|data| data.insert_temp(drag_state_key, drag));
        }
        let escape = ui.input(|input| input.key_pressed(Key::Escape));
        if escape && active.is_some() {
            if let Some(transaction) = active.take() {
                match transaction.cancel(draft) {
                    Ok(control::ScalarGestureEnd::Cancel { restored: true }) => {
                        change = ScalarChange::Changed;
                    }
                    Ok(_) => {}
                    Err(message) => error = Some(message),
                }
            }
            ui.data_mut(|data| data.insert_persisted(cancel_key, true));
        }
        if response.clicked() {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        if response.drag_stopped() {
            ui.data_mut(|data| {
                data.remove::<bool>(cancel_key);
                data.remove::<control::RotaryControlDrag>(drag_state_key);
            });
            if let Some(transaction) = active.take() {
                match transaction.commit(draft) {
                    Ok(control::ScalarGestureEnd::Commit { changed: true }) => {
                        change = ScalarChange::Changed;
                    }
                    Ok(control::ScalarGestureEnd::Commit { changed: false }) => {
                        if change == ScalarChange::Idle {
                            change = ScalarChange::Unchanged;
                        }
                    }
                    Ok(control::ScalarGestureEnd::Cancel { .. }) => {}
                    Err(message) => error = Some(message),
                }
            }
        }

        let mut step_delta = accesskit_steps(ui, id);
        let accesskit_positions: Vec<f64> = ui.input(|input| {
            use egui::accesskit::{Action, ActionData};
            input
                .accesskit_action_requests(id, Action::SetValue)
                .filter_map(|request| match request.data {
                    Some(ActionData::NumericValue(value)) => Some(value),
                    _ => None,
                })
                .collect()
        });
        let wheel_steps = if response.dragged() {
            0.
        } else {
            wheel(ui, &response)
        };
        step_delta += f64::from(wheel_steps);
        let (right, left, up, down, reset_key, enter_key, fine, host_modified, command_click) = ui
            .input(|input| {
                (
                    input.key_pressed(Key::ArrowRight),
                    input.key_pressed(Key::ArrowLeft),
                    input.key_pressed(Key::ArrowUp),
                    input.key_pressed(Key::ArrowDown),
                    input.key_pressed(Key::Home) || input.key_pressed(Key::Delete),
                    input.key_pressed(Key::Enter),
                    rotary_modifiers(input.modifiers).fine,
                    rotary_modifiers(input.modifiers).host_reserved,
                    input.modifiers.command,
                )
            });
        let exact_press_key = id.with("exact-press-origin");
        if let Some(pos) = primary_press_in(ui, response.rect)
            && (response.is_pointer_button_down_on() || response.clicked())
        {
            ui.memory_mut(|memory| memory.request_focus(id));
            ui.data_mut(|data| {
                if command_click {
                    data.insert_persisted(exact_press_key, [pos.x, pos.y]);
                } else {
                    data.remove::<[f32; 2]>(exact_press_key);
                }
            });
        }
        let exact_click_release = primary_release(ui).is_some_and(|pos| {
            ui.data_mut(|data| {
                let origin = data.get_persisted::<[f32; 2]>(exact_press_key);
                if origin.is_some() {
                    data.remove::<[f32; 2]>(exact_press_key);
                }
                response.rect.contains(pos)
                    && origin.is_some_and(|origin| {
                        let dx = pos.x - origin[0];
                        let dy = pos.y - origin[1];
                        dx * dx + dy * dy <= 64.
                    })
            })
        });
        if response.has_focus() {
            lock_arrows(ui, id);
            if !host_modified {
                step_delta += f64::from(right as i8 + up as i8);
                step_delta -= f64::from(left as i8 + down as i8);
            }
            if enter_key {
                begin_exact_entry(
                    ui,
                    id,
                    control.plain().unwrap_or_else(|| control.normalized()),
                    6,
                );
                ui.ctx().request_repaint();
            }
        }

        let mut one_shot_error = None;

        if active.is_none()
            && !host_modified
            && (response.double_clicked() || (response.has_focus() && reset_key))
        {
            match rotary_one_shot(draft, key, |transaction, draft| {
                rotary_control_reset(transaction, draft)
            }) {
                Ok(next) => change = next,
                Err(message) => one_shot_error = Some(message),
            }
        } else if active.is_none() && step_delta != 0. {
            match rotary_one_shot(draft, key, |transaction, draft| {
                rotary_control_step(transaction, draft, step_delta, fine)
            }) {
                Ok(next) => change = next,
                Err(message) => one_shot_error = Some(message),
            }
        } else if active.is_none()
            && let Some(position) = accesskit_positions.last().copied()
        {
            match rotary_one_shot(draft, key, |transaction, draft| {
                transaction.change(draft, Gesture::SetPosition(position))
            }) {
                Ok(next) => change = next,
                Err(message) => one_shot_error = Some(message),
            }
        } else if active.is_none() && exact_click_release {
            begin_exact_entry(
                ui,
                id,
                control.plain().unwrap_or_else(|| control.normalized()),
                6,
            );
            ui.ctx().request_repaint();
        }
        if error.is_none() {
            error = one_shot_error;
        }
    }

    let snapshot = ScalarSnapshot::bind(draft, key)?;
    let gesture = if active.is_some() {
        ScalarGestureVisualState::Active
    } else {
        ScalarGestureVisualState::Idle
    };
    let view = rotary_control_view(bounds, &snapshot, response.has_focus(), gesture).ok()?;
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::slider(
            true,
            view.accessibility.numeric_value,
            &view.accessibility.label,
        );
        info.current_text_value = Some(view.accessibility.value.clone());
        info
    });
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_numeric_value_step(view.accessibility.numeric_step);
        node.set_min_numeric_value(view.accessibility.numeric_minimum);
        node.set_max_numeric_value(view.accessibility.numeric_maximum);
    });
    let travel = draft.modulation_travel(key);
    let static_help = view.accessibility.help.as_str();
    let travel_help;
    let help = if let Some(travel) = travel {
        travel_help = format!(
            "{} Potential modulation travel spans {:.0}%–{:.0}% of normalized control travel around a {:.0}% base; it is a static depth bound, not live playback.",
            static_help,
            travel.low * 100.,
            travel.high * 100.,
            travel.base * 100.,
        );
        travel_help.as_str()
    } else {
        static_help
    };
    response = describe(response, &view.accessibility.label, help);
    paint_rotary_scalar(ui, &response, &view, exact_active);
    if let Some(travel) = travel {
        paint_range(
            ui,
            egui_point(view.layout.center),
            view.layout.diameter,
            [travel.low as f32, travel.base as f32, travel.high as f32],
        );
    }

    Some(ScalarOutcome {
        response,
        error,
        clear_error,
        canonical_change: change,
    })
}
