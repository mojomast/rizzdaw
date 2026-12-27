//! Cohesive modulation-matrix section: every occupied route in canonical
//! slot order, consuming `rizz_vm::forge::matrix` for geometry, copy and
//! focus order. Mutations go through the shared draft (`cycle_route`,
//! `set_route_present`, `set_plain`); chrome and input routing stay
//! host-owned here.
use super::super::{Studio, fx};
use super::controls::{self, ScalarCapture};
use super::dock::{self, Dock, Gesture};
use rizz_dsp::forge::params::V1;
use rizz_vm::forge::control::{Gesture as ScalarGesture, readout};
use rizz_vm::forge::matrix::{
    MATRIX_SECTION_COMPACT_WIDTH, MATRIX_SECTION_CONTROL_SPACING, MATRIX_SECTION_SPACING,
    MatrixSectionView, matrix_row_height, matrix_section_required_height, matrix_section_view,
};
use rizz_vm::forge::modulation::RouteField;
use rizz_vm::forge::{Draft, Target};
use rizzdaw_rune::design::{CAPTION, LABEL, NUMBER, Tokens};
use rune::{El, Key, Phase, Tx, col, el, row, text};
use serde_json::Value;

#[path = "matrix/automation.rs"]
mod automation;

const AUDITION: &str = "Draft audition previews up to the first 8 seconds of the score, not the playhead. It includes arrangement lanes and rack inputs but omits local M2 modulation. Check arrangement playback for the full result.";

fn percent(value: f64) -> String {
    format!("{:+.1}%", value * 100.)
}

// An unapplied patch can have a different route in this slot. Describe
// the document lane separately rather than attributing it to that draft.
fn depth_summary(manual: f64, lane: Option<f64>, dirty: bool) -> String {
    let manual = percent(manual);
    match lane {
        Some(value) if dirty => format!(
            "Draft manual {manual} · Applied slot lane {}",
            percent(value)
        ),
        Some(value) => format!(
            "Manual {manual} · Effective {} (lane override)",
            percent(value)
        ),
        None => format!("Manual {manual}"),
    }
}

fn route(draft: &Draft, slot: u64) -> Option<&Value> {
    draft.routes().iter().find(|r| r["slot"] == slot)
}

/// Both direct routing edits and restoring one applied route must respect
/// the same document lane. A read failure is not an empty lane bank.
pub(super) fn check_route_automation(s: &Studio, target: Target, slot: u64) -> Result<(), String> {
    let track = s
        .song
        .doc()
        .track(target.track)
        .ok_or("Forge track removed")?;
    let bank = rizz_engine::forge_node::lanes::Lanes::read(track)?;
    let key = format!("forge.matrix.{slot}.depth");
    if bank.lanes.iter().any(|lane| lane.target == key) {
        return Err(format!(
            "Clear Matrix {slot} depth automation before changing this route"
        ));
    }
    Ok(())
}

/// These are configured bounds for the destination, including every feeding
/// slot and via signal. The VM owns polarity, summation and clamping; its
/// readout also handles logarithmic destinations and time units.
fn travel(draft: &Draft, dest: &str) -> Option<String> {
    V1::destination(dest)?;
    let descriptor = V1::get(dest)?;
    let range = draft.modulation_travel(dest)?;
    let physical = |x: f64| readout(descriptor, &Value::from(x));
    Some(format!(
        "Base {}   ·   All routes {} – {}",
        physical(range.base),
        physical(range.low),
        physical(range.high)
    ))
}

fn populate(draft: &mut Draft, slot: u64, add: bool) -> Result<(), String> {
    // Canonical topology: neutral route contents and the changed-slot guard
    // live in the shared layer, never in a consumer copy.
    draft.set_route_present(slot, add)
}

fn cycle(draft: &mut Draft, slot: u64, field: &str, backwards: bool) -> Result<(), String> {
    let field = match field {
        "source" => RouteField::Source,
        "via" => RouteField::Via,
        "dest" => RouteField::Destination,
        _ => return Err("Unknown matrix column".into()),
    };
    draft.cycle_route(slot, field, backwards)
}

/// Height the editor must allocate for the cohesive matrix at this width,
/// including every occupied row and the add button.
pub(super) fn required_height(draft: &Draft, width: f32) -> f32 {
    let compact = width < MATRIX_SECTION_COMPACT_WIDTH;
    let rows = draft.routes().len();
    let can_add = draft.first_free_route_slot().is_some();
    matrix_section_required_height(compact, rows, can_add) + automation::height(rows)
}

#[derive(Clone, Copy)]
struct Row {
    target: Target,
    revision: u64,
    slot: u64,
    t: Tokens,
    enabled: bool,
}

impl Row {
    // The document target alone cannot distinguish a removed and reused
    // matrix slot, or a preset change within the same editor session.
    fn writable(self, s: &Studio) -> bool {
        self.enabled
            && !s.forge.playable
            && s.forge.editor.as_ref().is_some_and(|e| {
                e.page == super::editor::Page::Matrix
                    && !e.compare.comparing()
                    && e.writable(s, self.target)
            })
    }

    fn current(self, s: &Studio) -> bool {
        self.writable(s)
            && !super::control_edit_active(s)
            && s.forge
                .editor
                .as_ref()
                .is_some_and(|e| e.draft.edit_revision() == self.revision)
    }

    fn edit(self, s: &mut Studio, change: impl FnOnce(&mut Draft) -> Result<(), String>) -> bool {
        if !self.current(s) {
            return false;
        }
        super::edit(s, self.target, change);
        s.notice.is_empty()
    }

    fn change_route(
        self,
        s: &mut Studio,
        change: impl FnOnce(&mut Draft) -> Result<(), String>,
    ) -> bool {
        if !self.current(s) {
            return false;
        }
        if let Err(reason) = check_route_automation(s, self.target, self.slot) {
            s.notice = reason;
            return false;
        }
        self.edit(s, change)
    }

    fn page(self, s: &mut Studio, tx: &mut Tx, field: &str, delta: isize) {
        if !self.current(s) {
            return;
        }
        let Some(editor) = &s.forge.editor else {
            return;
        };
        let slots = editor
            .draft
            .routes()
            .iter()
            .filter_map(|r| r["slot"].as_u64());
        let next = if delta < 0 {
            slots.filter(|&slot| slot < self.slot).max()
        } else {
            slots.filter(|&slot| slot > self.slot).min()
        };
        if let Some(slot) = next {
            let key = format!("forge-matrix-{slot}-{field}");
            dock::focus(s, tx, &key);
            tx.scroll_into_view(key);
        }
    }

    fn paging(self, face: El, field: &'static str) -> El {
        face.on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            let delta = match ev.key {
                Key::PageUp => -1,
                Key::PageDown => 1,
                _ => return false,
            };
            self.page(s, tx, field, delta);
            true
        })
    }

    fn press_choice(
        self,
        s: &mut Studio,
        tx: &mut Tx,
        focus_key: impl Into<String>,
        field: &'static str,
    ) {
        if self.current(s) {
            dock::focus(s, tx, focus_key);
            self.change_route(s, |d| cycle(d, self.slot, field, false));
            tx.instant();
        }
    }

    fn choice(
        self,
        route: &Value,
        field: &'static str,
        label: &str,
        width: f32,
        dock: &Dock,
    ) -> El {
        let value = route[field].as_str().unwrap_or("None");
        let caption = if field == "dest" {
            super::editor::routing::target_name(value).to_owned()
        } else {
            super::editor::routing::source_name(value)
        };
        let slot = self.slot;
        let key = format!("forge-matrix-{slot}-{field}");
        let change = move |s: &mut Studio, back| {
            self.change_route(s, |d| cycle(d, slot, field, back));
        };
        let face = fx::button(
            self.t,
            key.clone(),
            &format!("{label}: {caption}"),
            width,
            false,
            self.enabled,
            move |s| change(s, false),
        )
        .label(format!("Matrix slot {slot} {label}: {caption}"))
        .help(format!(
            "{} Click or Enter advances; right-click reverses. {} step both ways. PgUp/PgDn moves between occupied slots. ID: {value}",
            match field {
                "via" => "Scale the source by an optional second signal.",
                "dest" => V1::get(value).map_or("Control to modulate.", |d| d.help),
                _ => "Choose the modulation signal.",
            },
            if dock.enabled() { "Up/Down" } else { "arrows" }
        ));
        if !self.enabled {
            return face;
        }
        let face = self
            .paging(face, field)
            .press_on_return()
            .on_secondary_press(move |s: &mut Studio, _, tx| {
                if self.current(s) {
                    dock::focus(s, tx, format!("forge-matrix-{slot}-{field}"));
                    change(s, true);
                }
            })
            .on_step(move |s: &mut Studio, delta, tx| {
                change(s, (delta as f64) < 0.);
                tx.instant();
            });
        let face = if dock.enabled() {
            let focus_key = key.clone();
            face.on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                self.press_choice(s, tx, focus_key.clone(), field);
            })
        } else {
            face
        };
        dock.bind(face, key, move |s, gesture, tx| {
            match gesture {
                Gesture::Press => change(s, false),
                Gesture::Step(delta, _) => change(s, delta < 0),
                Gesture::Page(delta) => self.page(s, tx, field, delta),
                Gesture::Reset => return,
            }
            tx.instant();
        })
    }

    /// Signed-depth slider. Reads and writes the canonical override scalar:
    /// the route's stored depth applies until the musician edits, then the
    /// override replaces it — `Draft::set_plain` owns that representation.
    fn depth(self, draft: &Draft, width: f32, dock: &Dock, spoken: &str) -> El {
        let slot = self.slot;
        let key = format!("matrix.{slot}.depth");
        let (Some(desc), Some(value)) = (V1::get(&key), draft.plain(&key)) else {
            return text("Depth unavailable")
                .key("forge-matrix-depth-unavailable")
                .font(CAPTION)
                .color(self.t.secondary);
        };
        let min = f64::from(desc.min);
        let max = f64::from(desc.max);
        let set = move |s: &mut Studio, next: f64| {
            if next.is_finite() {
                let next = next.clamp(min, max);
                self.edit(s, |d| {
                    if d.plain(desc.key) == Some(next) {
                        return Ok(());
                    }
                    d.set_plain(desc.key, next)
                });
            }
        };
        let t = self.t;
        let ink = if self.enabled { t.accent } else { t.secondary };
        let center = width * 0.5;
        let extent = value as f32 * (center - 6.);
        let readout = percent(value);
        let control = format!("forge-matrix-{slot}-depth");
        let overridden = draft.patch()["set"].get(&key).is_some();
        let face = el()
            .key(control.clone())
            .role("slider")
            .label(format!("Matrix slot {slot} signed manual depth. Delete or double press: zero manual depth only."))
            .range_value(value, min, max)
            .a11y_value(spoken.to_owned())
            .help(format!(
                "{spoken} Drag horizontally, Shift for fine control. {} step 1%. Delete or double press: zero manual depth, keeping lane points. PgUp/PgDn moves between slots. {}",
                if dock.enabled() { "Up/Down" } else { "arrows" },
                if overridden {
                    "The manual value overrides the stored route depth."
                } else {
                    "The route's stored depth is used until edited."
                }
            ))
            .size(width, 30.)
            .center()
            .radius(t.control_radius)
            .fill(t.raised)
            .child(text(format!("Manual {readout}")).font(NUMBER).color(ink))
            .child(el().size(width - 12., 2.).absolute(6., 25.).fill(t.stroke))
            .child(
                el().size(extent.abs().max(1.), 2.)
                    .absolute(center + extent.min(0.), 25.)
                    .fill(ink),
            )
            .child(
                el().size(4., 6.)
                    .absolute(center + extent - 2., 23.)
                    .radius(2.)
                    .fill(ink),
            );
        if !self.enabled {
            return face.disabled(true);
        }
        let face = face
            .focusable(true)
            .focus_ring(2., 1., t.text)
            .hover_fill(t.stroke)
            .on_key_preview(move |s: &mut Studio, ev, tx| {
                if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                    return false;
                }
                match ev.key {
                    Key::PageUp => self.page(s, tx, "depth", -1),
                    Key::PageDown => self.page(s, tx, "depth", 1),
                    Key::Delete => set(s, f64::from(desc.default)),
                    _ => return false,
                }
                tx.instant();
                true
            })
            .on_step(move |s: &mut Studio, delta, tx| {
                set(s, value + delta as f64 / 100.);
                tx.instant();
            })
            .on_step_limit(move |s: &mut Studio, end, tx| {
                set(s, if end { max } else { min });
                tx.instant();
            })
            .on_set_value(move |s: &mut Studio, v, tx| {
                set(s, v);
                tx.instant();
            })
            .on_double_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                if !controls::accept_press(s, self.target, desc.key, tx) {
                    return;
                }
                set(s, f64::from(desc.default));
                tx.instant();
            })
            .on_drag(move |s: &mut Studio, drag, tx| {
                controls::press_phase(s, self.target, desc.key, drag);
                if drag.phase == Phase::Down {
                    if !self.current(s) {
                        return;
                    }
                    s.forge.controls.transaction = s
                        .forge
                        .editor
                        .as_ref()
                        .and_then(|e| ScalarCapture::begin(&e.draft, desc.key));
                    drag.data = width - 12.;
                    dock::focus(s, tx, format!("forge-matrix-{slot}-depth"));
                    return;
                }
                // Only consume our own scalar gesture. The shared transaction
                // validates each move and restores even absent overrides.
                if drag.data <= 0.
                    || s.forge
                        .controls
                        .transaction
                        .as_ref()
                        .is_none_or(|tr| tr.key() != desc.key)
                    || !s
                        .forge
                        .editor
                        .as_ref()
                        .is_some_and(|e| e.draft.target() == self.target)
                {
                    return;
                }
                let Some(mut tr) = s.forge.controls.transaction.take() else {
                    return;
                };
                // A move bumps the draft revision. From here the scalar
                // transaction, not the down-frame revision, checks ownership.
                let cancel = drag.cancelled() || !drag.dx.is_finite() || !self.writable(s);
                let scale = if drag.press_mods().shift { 0.1 } else { 1. };
                let position =
                    tr.baseline_normalized() + f64::from(drag.dx) * scale / f64::from(drag.data);
                let mut ongoing = None;
                super::edit(s, self.target, |d| {
                    if cancel {
                        return tr.finish(d, true);
                    }
                    tr.change(d, ScalarGesture::SetPosition(position.clamp(0., 1.)))?;
                    if drag.phase == Phase::Up {
                        tr.finish(d, false)?;
                    } else {
                        ongoing = Some(tr);
                    }
                    Ok(())
                });
                s.forge.controls.transaction = ongoing;
                tx.instant();
            });
        dock.bind(face, control, move |s, gesture, tx| {
            match gesture {
                Gesture::Step(delta, _) => set(s, value + f64::from(delta) / 100.),
                Gesture::Reset => set(s, f64::from(desc.default)),
                Gesture::Page(delta) => self.page(s, tx, "depth", delta),
                Gesture::Press => return,
            }
            tx.instant();
        })
    }
}

/// Render the cohesive matrix section: canonical title and status, every
/// occupied route row in matrix-slot order, then the add button for the
/// first free slot. Rows keep the canonical five-stop focus order — source,
/// via, destination, depth, remove — which the row-major element order
/// hands to both Tab traversal and the docked ring.
pub(super) fn view(
    s: &Studio,
    draft: &Draft,
    t: Tokens,
    w: f32,
    _h: f32,
    enabled: bool,
    dock: &Dock,
) -> El {
    let compact = w < MATRIX_SECTION_COMPACT_WIDTH;
    let target = draft.target();
    let revision = draft.edit_revision();
    let height = matrix_section_required_height(
        compact,
        draft.routes().len(),
        draft.first_free_route_slot().is_some(),
    );
    let view: MatrixSectionView = match matrix_section_view(draft, w, height) {
        Ok(view) => view,
        Err(e) => {
            return col()
                .size(w, height)
                .key("forge-matrix-section")
                .child(text(e).font(CAPTION).color(t.secondary));
        }
    };
    let mut body = col()
        .size(w, height + automation::height(view.rows.len()))
        .key("forge-matrix-section")
        .role("group")
        .label("Modulation matrix")
        .gap(MATRIX_SECTION_SPACING);
    body = body.child(
        text(format!(
            "{} · Audition: first 8 s, excludes local modulation",
            view.title
        ))
        .font(CAPTION)
        .color(t.accent)
        .key("forge-matrix-title")
        .label(format!("{}. {AUDITION}", view.title))
        .help(AUDITION),
    );
    body = body.child(
        text(view.status_text.clone())
            .font(CAPTION)
            .color(t.secondary)
            .key("forge-matrix-status")
            .label(view.accessibility_status.clone()),
    );
    let row_height = matrix_row_height(compact);
    // Share one read of the applied lanes between the route cards and the
    // automation controls. The slider itself always edits the manual value.
    let bank = automation::bank(s, draft);
    let tick = s.position.max(0);
    let dirty = draft.dirty();
    for row_view in &view.rows {
        let slot = row_view.slot;
        let r = Row {
            target,
            revision,
            slot,
            t,
            enabled,
        };
        let Some(route_value) = route(draft, slot) else {
            continue;
        };
        let slot_label = text(format!("{slot:02}"))
            .w(28.)
            .font(LABEL)
            .color(t.secondary)
            .key(format!("forge-matrix-{slot}-label"));
        // Ring order is registration order, so every row control is
        // constructed in the canonical focus order — source, via,
        // destination, depth, remove — before the visual layout composes
        // them. Direct Tab traversal follows the same order in both layouts.
        let (source_w, via_w, dest_w, depth_w) = if compact {
            // Use the same two choice lines as the VM's compact_route_frame.
            // Only the depth strip differs from the VM's rotary presentation.
            (
                row_view.source.bounds.width,
                row_view.via.bounds.width,
                row_view.destination.bounds.width,
                w - 64. - MATRIX_SECTION_CONTROL_SPACING,
            )
        } else {
            let spacing = MATRIX_SECTION_CONTROL_SPACING;
            let fixed = 28. + 64. + 160. + spacing * 5.;
            let fluid = (w - fixed).max(120.);
            (fluid * 0.36, fluid * 0.28, fluid * 0.36, 160.)
        };
        let source = r.choice(route_value, "source", "Source", source_w, dock);
        let via = r.choice(route_value, "via", "Via", via_w, dock);
        let dest = r.choice(route_value, "dest", "To", dest_w, dock);
        let points = automation::points(bank.as_ref(), slot);
        let lane = rizz_engine::automation::evaluate(points, tick);
        let summary = depth_summary(row_view.depth.physical_value, lane, dirty);
        let spoken = if lane.is_some() {
            format!("{summary} at tick {tick}. The lane replaces manual depth during playback.")
        } else {
            format!("{summary}.")
        };
        let depth = r.depth(draft, depth_w, dock, &spoken);
        let remove_key = format!("forge-matrix-{slot}-route");
        let remove_face = fx::button(t, remove_key.clone(), "Remove", 64., false, enabled, |_| {})
            .label(format!("Remove route in matrix slot {slot}"))
            .help(if lane.is_some() {
                "Use Clear lane before removing or changing this route."
            } else {
                "Remove this route and its manual depth override."
            });
        let remove = if enabled {
            let remove = move |s: &mut Studio, tx: &mut Tx| {
                if !tx.key_repeat() && r.change_route(s, |d| populate(d, slot, false)) {
                    dock::focus(s, tx, "forge-matrix-add");
                    tx.scroll_into_view("forge-matrix-add");
                }
            };
            // A stable row key preserves keyboard focus through reordering, but
            // Rune resolves a held click against the newly mounted callback.
            let stamp = (target, slot, revision);
            let button = r
                .paging(remove_face, "route")
                .press_on_return()
                .on_pressing_change(move |s: &mut Studio, down, _| {
                    // The release notification precedes activation.
                    if down {
                        s.forge.controls.matrix_remove_down = r.current(s).then_some(stamp);
                    }
                })
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    // A stationary captured pointer can outlive a resize. Check
                    // the release against the button as drawn now, too.
                    if let Some(point) = tx.press_point()
                        && (s.forge.controls.matrix_remove_down.take() != Some(stamp)
                            || !(0.0..point.w).contains(&point.x)
                            || !(0.0..point.h).contains(&point.y))
                    {
                        return;
                    }
                    remove(s, tx);
                });
            dock.bind(button, remove_key, move |s, g, tx| match g {
                Gesture::Press => remove(s, tx),
                Gesture::Page(delta) => r.page(s, tx, "route", delta),
                _ => (),
            })
        } else {
            remove_face
        };
        // A queued assistive press resolves the mounted path again at dispatch.
        // Keep the focus key, but retire that path when what Remove would
        // delete changes. An unrelated row edit must not unmount this button.
        // A slot can be deleted and recreated with identical data in one update.
        let written = draft.route_revision(slot);
        let manual = draft.patch()["set"].get(format!("matrix.{slot}.depth"));
        let remove = el()
            .key(format!(
                "remove-{target:?}-{written:?}-{route_value}-{manual:?}"
            ))
            .size(64., 30.)
            .child(remove);
        let row_el = if compact {
            col()
                .gap(MATRIX_SECTION_CONTROL_SPACING)
                .child(
                    row()
                        .gap(MATRIX_SECTION_CONTROL_SPACING)
                        .items_center()
                        .child(slot_label)
                        .child(source),
                )
                .child(
                    row()
                        .gap(MATRIX_SECTION_CONTROL_SPACING)
                        .child(el().w(row_view.source.bounds.x - MATRIX_SECTION_CONTROL_SPACING))
                        .child(via)
                        .child(dest),
                )
                .child(
                    row()
                        .gap(MATRIX_SECTION_CONTROL_SPACING)
                        .child(depth)
                        .child(remove),
                )
        } else {
            row()
                .gap(MATRIX_SECTION_CONTROL_SPACING)
                .items_center()
                .child(slot_label)
                .child(source)
                .child(via)
                .child(dest)
                .child(depth)
                .child(remove)
        };
        let range = travel(draft, &row_view.destination_value)
            .unwrap_or_else(|| "Destination range unavailable".into());
        let base = percent(row_view.depth.base_depth);
        let line = if lane.is_some() {
            format!("{summary} · Del: zero manual")
        } else {
            format!("Stored {base} · {summary} · Del: zero manual")
        };
        // One coherent accessible description per route row: canonical
        // source/via/destination identity, signed effective depth, stored
        // route depth, and static destination travel range with physical
        // units. Matrix routing is not rack macro ownership.
        let route_name = match &row_view.via_value {
            Some(via) => format!(
                "{} via {} to {}",
                row_view.source_value, via, row_view.destination_value
            ),
            None => format!(
                "{} to {}",
                row_view.source_value, row_view.destination_value
            ),
        };
        let override_note = if row_view.depth.depth_overridden {
            "Manual depth override is present."
        } else if lane.is_some() {
            "Stored route depth remains the non-lane fallback."
        } else {
            "Stored route depth applies until edited."
        };
        let lane_note = if lane.is_some() {
            " Clear the depth lane before changing or removing this route."
        } else {
            ""
        };
        let route_summary = format!(
            "Matrix {slot} route: {route_name}. {spoken} Stored depth {base}. Static draft range: {range}. {override_note}{lane_note}"
        );
        let bounds = text(range.clone())
            .font(CAPTION)
            .color(t.text)
            .key(format!("forge-matrix-{slot}-travel"))
            .label(format!("Matrix {slot} static draft range: {range}."))
            .help("Static draft bounds summed across routes, excluding automation and live input.");
        let stored = text(line)
            .font(CAPTION)
            .color(if lane.is_some() { t.accent } else { t.secondary })
            .key(format!("forge-matrix-{slot}-stored"))
            .label(format!("Matrix {slot}. {spoken} Delete on the slider zeros only the manual value."))
            .help(format!("Stored route depth {base}. {spoken} Delete on the slider zeros only the manual value. Clear lane restores manual control."));
        let mut card = col()
            .key(format!("forge-matrix-row-{slot}"))
            .role("group")
            .label(route_summary)
            .size(w, row_height)
            .gap(4.)
            .child(row_el)
            .child(bounds)
            .child(stored);
        if !compact {
            card = card.child(el().size(w, 1.).fill(t.stroke));
        }
        body = body.child(card);
    }
    if let Some(add) = &view.add_route {
        let slot = add.slot;
        // The add button keeps one stable key distinct from the per-slot
        // remove keys: sharing a slot key would collide with the exiting
        // remove button during the add/remove transition, confusing both
        // keyboard focus and scroll reveals.
        let add_key = "forge-matrix-add";
        let add_face = fx::button(t, add_key, "Add route", 96., false, enabled, |_| {})
            .label(format!("Add route in matrix slot {slot}"))
            .help("Start a modulation route at zero depth in this matrix slot.");
        let add_button = if enabled {
            let r = Row {
                target,
                revision,
                slot,
                t,
                enabled,
            };
            dock.button(add_face, add_key, move |s, tx| {
                if !tx.key_repeat() && r.edit(s, |d| populate(d, slot, true)) {
                    let key = format!("forge-matrix-{slot}-source");
                    dock::focus(s, tx, &key);
                    tx.scroll_into_view(key);
                }
            })
        } else {
            add_face
        };
        body = body.child(add_button);
    }
    if view.row_count == 0 {
        body = body.child(
            text("No routes yet · Add a route, then set its signed depth.")
                .key("forge-matrix-empty")
                .font(CAPTION)
                .color(t.secondary),
        );
    } else {
        body = body.child(automation::view(
            s,
            draft,
            t,
            bank.as_ref(),
            enabled,
            dock,
            &view,
        ));
    }
    // The editor replaces this section's outer key with its page key. Keep an
    // inner owner scope so a press begun in one instrument cannot complete in
    // a same-shaped matrix after the editor owner changes.
    el().size(w, height + automation::height(view.rows.len()))
        .child(
            el().size(w, height + automation::height(view.rows.len()))
                .key(format!(
                    "forge-matrix-owner-{}-{}",
                    target.track, target.slot
                ))
                .child(body),
        )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use rizz_core::{DeviceId, TrackId};
    use rune::{Cx, Env, KeyEvent, Mods, Runtime};
    use std::cell::RefCell;

    #[test]
    fn physical_travel_uses_polarity_via_overrides_and_destination_taper() {
        let target = Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 0,
        };
        let patch = json!({"version":1,
        "set":{"filter1.cutoff":0.5,"matrix.2.depth":0.9,"glide.time":0.25,"lfo1.bipolar":false},
        "route":[
            {"slot":2,"source":"env1","via":"bend","dest":"filter1.cutoff","depth":0.1},
            {"slot":7,"source":"lfo1","dest":"glide.time","depth":-0.125},
            {"slot":9,"source":"constant","dest":"glide.time","depth":0.125}
        ]});
        let mut d = Draft::new(target, patch).unwrap();
        assert_eq!(
            travel(&d, "filter1.cutoff").unwrap(),
            "Base 632.46 Hz   ·   All routes 20.00 Hz – 20.000 kHz"
        );
        assert_eq!(
            travel(&d, "glide.time").unwrap(),
            "Base 500.0 ms   ·   All routes 500.0 ms – 750.0 ms"
        );
        populate(&mut d, 9, false).unwrap();
        assert_eq!(
            travel(&d, "glide.time").unwrap(),
            "Base 500.0 ms   ·   All routes 250.0 ms – 500.0 ms"
        );
        assert!(travel(&d, "osc1.pos").is_none());
        assert!(travel(&d, "filter1.mode").is_none());
    }

    fn normalize_routes(draft: &mut Draft, slots: &[u64]) {
        for slot in 1..=16 {
            if route(draft, slot).is_some() {
                populate(draft, slot, false).unwrap();
            }
        }
        for &slot in slots {
            populate(draft, slot, true).unwrap();
        }
    }

    fn mount_sized<const WIDTH: u16, const HEIGHT: u16>(s: Studio) -> Runtime<Studio> {
        Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| crate::forge::view(s, WIDTH as f32, HEIGHT as f32),
            (WIDTH as f32, HEIGHT as f32),
            Env::new(true, 1.),
        )
    }

    fn mounted_slots<const WIDTH: u16, const HEIGHT: u16>(
        folder: &rizzdaw_cli::Staging,
        docked: bool,
        slots: &[u64],
    ) -> anyhow::Result<Runtime<Studio>> {
        let path = crate::Controller::create(&folder.path().join("Matrix.rizz"))?;
        let mut score = crate::Score::load(&path, true)?;
        score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut s = Studio::new(score);
        crate::forge::open_first_editor_matrix(&mut s);
        if docked {
            s.switch(crate::Page::Arrange);
            s.layout.bottom_tab = crate::layout::BottomTab::Devices;
            s.layout.bottom_open = true;
        }
        normalize_routes(&mut s.forge.editor.as_mut().unwrap().draft, slots);
        let mut rt = mount_sized::<WIDTH, HEIGHT>(s);
        rt.frame(0.016);
        Ok(rt)
    }

    fn mounted(folder: &rizzdaw_cli::Staging, docked: bool) -> anyhow::Result<Runtime<Studio>> {
        if docked {
            mounted_slots::<580, 640>(folder, true, &[2, 16])
        } else {
            mounted_slots::<960, 640>(folder, false, &[2, 16])
        }
    }

    fn key(rt: &mut Runtime<Studio>, key: Key) {
        let ev = KeyEvent::from(key);
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
    }

    fn focus_matrix(rt: &mut Runtime<Studio>, key: &str) {
        rt.update(|s, tx| dock::focus(s, tx, key));
        rt.frame(0.016);
    }

    fn matrix_active(rt: &Runtime<Studio>, docked: bool) -> Option<String> {
        if docked {
            rt.state.forge.dock_cursor.clone()
        } else {
            rt.presented_focus_key().map(str::to_owned)
        }
    }

    fn navigation_unchanged(
        rt: &Runtime<Studio>,
        before: &std::sync::Arc<rizz_core::Document>,
        patch: &Value,
        revision: u64,
        document_revision: u64,
        undo: usize,
        redo: usize,
    ) {
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.edit_revision(), revision);
        assert_eq!(draft.patch(), patch);
        assert!(std::sync::Arc::ptr_eq(before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), document_revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), redo);
    }

    thread_local! {
        static PASSED_PAGES: RefCell<Vec<(Key, Mods)>> = RefCell::new(Vec::new());
    }

    fn record_unhandled(_s: &mut Studio, ev: &KeyEvent, _tx: &mut Tx) -> bool {
        PASSED_PAGES.with(|pages| pages.borrow_mut().push((ev.key.clone(), ev.mods)));
        false
    }

    #[test]
    fn docked_depth_guidance_keeps_one_stop_between_destination_and_remove() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = mounted(&folder, true)?;
        rt.update(|s, tx| dock::focus(s, tx, "forge-matrix-2-dest"));
        rt.frame(0.016);
        for expected in [
            "forge-matrix-2-depth",
            "forge-matrix-2-route",
            "forge-matrix-16-source",
        ] {
            key(&mut rt, Key::Right);
            assert_eq!(rt.state.forge.dock_cursor.as_deref(), Some(expected));
        }
        Ok(())
    }

    #[test]
    fn mounted_paging_keeps_the_column_and_skips_empty_slots() -> anyhow::Result<()> {
        for docked in [false, true] {
            let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let mut rt = mounted(&folder, docked)?;
            let before = rt.state.song.doc().clone();
            let (x, y) = rt.find("forge-matrix-2-via").unwrap();
            rt.secondary_down(x + 8., y + 8.);
            rt.secondary_up(x + 8., y + 8.);
            rt.frame(0.016);
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            assert_eq!(route(draft, 2).unwrap()["via"], "macro8");
            let revision = draft.edit_revision();
            key(&mut rt, Key::PageDown);
            assert_eq!(
                rt.state
                    .forge
                    .editor
                    .as_ref()
                    .unwrap()
                    .draft
                    .edit_revision(),
                revision
            );
            key(&mut rt, Key::Up);
            key(&mut rt, Key::PageUp);
            key(&mut rt, Key::Up);
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            assert_eq!(route(draft, 16).unwrap()["via"], "lfo1");
            assert!(route(draft, 2).unwrap().get("via").is_none());
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn mounted_sparse_paging_clamps_endpoints_and_repeats_without_edits() -> anyhow::Result<()> {
        for docked in [false, true] {
            let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let mut rt = if docked {
                mounted_slots::<580, 640>(&folder, true, &[2, 7, 16])?
            } else {
                mounted_slots::<960, 640>(&folder, false, &[2, 7, 16])?
            };
            rt.update(|s, _| {
                let draft = &mut s.forge.editor.as_mut().unwrap().draft;
                draft.set_plain("filter1.cutoff", 1200.).unwrap();
                draft.set_plain("matrix.7.depth", 0.25).unwrap();
            });
            rt.frame(0.016);
            let before = rt.state.song.doc().clone();
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            let patch = draft.patch().clone();
            let revision = draft.edit_revision();
            let document_revision = rt.state.song.ctl.document_revision();
            let undo = rt.state.song.ctl.undo_stack().undo_len();
            let redo = rt.state.song.ctl.undo_stack().redo_len();
            let check = |rt: &Runtime<Studio>| {
                navigation_unchanged(rt, &before, &patch, revision, document_revision, undo, redo)
            };

            focus_matrix(&mut rt, "forge-matrix-2-depth");
            assert_eq!(
                matrix_active(&rt, docked).as_deref(),
                Some("forge-matrix-2-depth")
            );
            for _ in 0..2 {
                key(&mut rt, Key::PageUp);
                assert_eq!(
                    matrix_active(&rt, docked).as_deref(),
                    Some("forge-matrix-2-depth")
                );
                check(&rt);
            }
            for (key_input, expected) in [
                (Key::PageDown, "forge-matrix-7-depth"),
                (Key::PageDown, "forge-matrix-16-depth"),
                (Key::PageDown, "forge-matrix-16-depth"),
                (Key::PageDown, "forge-matrix-16-depth"),
                (Key::PageDown, "forge-matrix-16-depth"),
                (Key::PageUp, "forge-matrix-7-depth"),
                (Key::PageUp, "forge-matrix-2-depth"),
                (Key::PageUp, "forge-matrix-2-depth"),
            ] {
                key(&mut rt, key_input);
                assert_eq!(matrix_active(&rt, docked).as_deref(), Some(expected));
                check(&rt);
            }

            focus_matrix(&mut rt, "forge-matrix-2-source");
            key(&mut rt, Key::PageUp);
            assert_eq!(
                matrix_active(&rt, docked).as_deref(),
                Some("forge-matrix-2-source")
            );
            focus_matrix(&mut rt, "forge-matrix-16-route");
            key(&mut rt, Key::PageDown);
            assert_eq!(
                matrix_active(&rt, docked).as_deref(),
                Some("forge-matrix-16-route")
            );
            check(&rt);
        }
        Ok(())
    }

    #[test]
    fn modified_page_keys_pass_through_without_matrix_navigation() -> anyhow::Result<()> {
        for docked in [false, true] {
            let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let mut rt = if docked {
                mounted_slots::<580, 640>(&folder, true, &[2, 7, 16])?
            } else {
                mounted_slots::<960, 640>(&folder, false, &[2, 7, 16])?
            };
            rt.on_key = Some(record_unhandled);
            PASSED_PAGES.with(|pages| pages.borrow_mut().clear());
            rt.update(|s, _| {
                let draft = &mut s.forge.editor.as_mut().unwrap().draft;
                draft.set_plain("filter1.cutoff", 1200.).unwrap();
                draft.set_plain("matrix.7.depth", 0.25).unwrap();
            });
            rt.frame(0.016);
            let before = rt.state.song.doc().clone();
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            let patch = draft.patch().clone();
            let revision = draft.edit_revision();
            let document_revision = rt.state.song.ctl.document_revision();
            let undo = rt.state.song.ctl.undo_stack().undo_len();
            let redo = rt.state.song.ctl.undo_stack().redo_len();

            focus_matrix(&mut rt, "forge-matrix-2-depth");
            key(&mut rt, Key::PageDown);
            assert_eq!(
                matrix_active(&rt, docked).as_deref(),
                Some("forge-matrix-7-depth")
            );
            PASSED_PAGES.with(|pages| assert!(pages.borrow().is_empty()));

            focus_matrix(&mut rt, "forge-matrix-2-depth");
            let combinations = [
                Mods::CTRL,
                Mods::ALT,
                Mods::CMD,
                Mods::LOGO,
                Mods::CTRL | Mods::SHIFT,
            ];
            for mods in combinations {
                for page in [Key::PageUp, Key::PageDown] {
                    let ev = KeyEvent { key: page, mods };
                    rt.key(ev.clone());
                    rt.key_up(ev);
                    rt.frame(0.016);
                }
            }
            PASSED_PAGES.with(|pages| {
                let pages = pages.borrow();
                assert_eq!(pages.len(), combinations.len() * 2);
                assert!(
                    pages
                        .iter()
                        .all(|(key, _)| matches!(key, Key::PageUp | Key::PageDown))
                );
            });
            assert_eq!(
                matrix_active(&rt, docked).as_deref(),
                Some("forge-matrix-2-depth")
            );
            navigation_unchanged(
                &rt,
                &before,
                &patch,
                revision,
                document_revision,
                undo,
                redo,
            );
        }
        Ok(())
    }

    #[test]
    fn delete_recreate_rejects_stale_docked_choice_without_focus_redirect() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = mounted_slots::<580, 640>(&folder, true, &[2, 16])?;
        focus_matrix(&mut rt, "forge-matrix-16-via");
        assert_eq!(
            rt.state.forge.dock_cursor.as_deref(),
            Some("forge-matrix-16-via")
        );
        let before_doc = rt.state.song.doc().clone();
        let document_revision = rt.state.song.ctl.document_revision();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        let redo = rt.state.song.ctl.undo_stack().redo_len();
        let old = {
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            Row {
                target: draft.target(),
                revision: draft.edit_revision(),
                slot: 2,
                t: rt.state.direction().tokens(),
                enabled: true,
            }
        };

        rt.update(|s, _| {
            let draft = &mut s.forge.editor.as_mut().unwrap().draft;
            populate(draft, 2, false).unwrap();
            populate(draft, 2, true).unwrap();
        });
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let patch = draft.patch().clone();
        let revision = draft.edit_revision();
        assert_ne!(revision, old.revision);
        assert!(!old.current(&rt.state));

        let mut tx = Tx::default();
        old.press_choice(&mut rt.state, &mut tx, "forge-matrix-2-via", "via");
        assert_eq!(
            rt.state.forge.dock_cursor.as_deref(),
            Some("forge-matrix-16-via")
        );
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.edit_revision(), revision);
        assert_eq!(draft.patch(), &patch);
        assert!(std::sync::Arc::ptr_eq(&before_doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), document_revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), redo);
        rt.frame(0.016);
        assert_eq!(
            rt.state.forge.dock_cursor.as_deref(),
            Some("forge-matrix-16-via")
        );
        Ok(())
    }

    fn remove_id(rt: &Runtime<Studio>, slot: u64) -> rune::accesskit::NodeId {
        let key = format!("forge-matrix-{slot}-route");
        rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(key.as_str()))
            .expect("Remove is exposed")
            .0
    }

    #[test]
    fn queued_remove_cannot_follow_identical_slot_recreation() -> anyhow::Result<()> {
        use rune::accesskit::Action;

        let remove = "forge-matrix-2-route";
        for docked in [false, true] {
            let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let mut rt = mounted(&folder, docked)?;
            focus_matrix(&mut rt, "forge-matrix-16-route");
            let old = remove_id(&rt, 2);
            let survivor = remove_id(&rt, 16);
            let doc = rt.state.song.doc().clone();
            let doc_revision = rt.state.song.ctl.document_revision();
            let undo = rt.state.song.ctl.undo_stack().undo_len();
            let redo = rt.state.song.ctl.undo_stack().redo_len();
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            let revision = draft.edit_revision();
            let patch = draft.patch().clone();

            // Queue against the old tree, then replace the route without an
            // intervening frame in which the slot is visibly empty.
            let right = KeyEvent::from(Key::Right);
            rt.key(right.clone());
            rt.key_up(right);
            assert!(rt.accessibility_action(remove, Action::Click, None));
            rt.update(|s, _| {
                let draft = &mut s.forge.editor.as_mut().unwrap().draft;
                populate(draft, 2, false).unwrap();
                populate(draft, 2, true).unwrap();
                assert_eq!(draft.patch(), &patch);
            });
            rt.frame(0.016);
            navigation_unchanged(&rt, &doc, &patch, revision + 2, doc_revision, undo, redo);
            assert_ne!(remove_id(&rt, 2), old);
            assert_eq!(remove_id(&rt, 16), survivor);

            assert!(rt.accessibility_action(remove, Action::Click, None));
            rt.frame(0.016);
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            assert_eq!(draft.edit_revision(), revision + 3);
            assert!(route(draft, 2).is_none());
            assert!(route(draft, 16).is_some());
        }
        Ok(())
    }

    #[test]
    fn queued_accessible_remove_cannot_follow_a_revised_route() -> anyhow::Result<()> {
        use rune::accesskit::Action;

        let via = "forge-matrix-2-via";
        let remove = "forge-matrix-2-route";
        for docked in [false, true] {
            let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let mut rt = mounted(&folder, docked)?;
            // Direct focus starts on the Matrix tab, where Right leaves the
            // page. On Via it would make a second edit. Use a non-stepping
            // button there; in the dock Right moves from Via to destination.
            let start = if docked { via } else { "forge-matrix-16-route" };
            focus_matrix(&mut rt, start);
            assert_eq!(matrix_active(&rt, docked).as_deref(), Some(start));
            let old = remove_id(&rt, 2);
            let doc = rt.state.song.doc().clone();
            let doc_revision = rt.state.song.ctl.document_revision();
            let undo = rt.state.song.ctl.undo_stack().undo_len();
            let redo = rt.state.song.ctl.undo_stack().redo_len();
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            let revision = draft.edit_revision();
            let mut expected = Draft::new(draft.target(), draft.patch().clone()).unwrap();
            cycle(&mut expected, 2, "via", false).unwrap();
            let check = |rt: &Runtime<Studio>, expected: &Draft| {
                navigation_unchanged(
                    rt,
                    &doc,
                    expected.patch(),
                    revision + expected.edit_revision(),
                    doc_revision,
                    undo,
                    redo,
                );
            };

            // The intervening key can rebuild handlers before the queue drains.
            assert!(rt.accessibility_action(via, Action::Click, None));
            let right = KeyEvent::from(Key::Right);
            rt.key(right.clone());
            rt.key_up(right);
            assert!(rt.accessibility_action(remove, Action::Click, None));
            let queued = &rt.state.forge.editor.as_ref().unwrap().draft;
            assert_eq!(queued.edit_revision(), revision);
            rt.frame(0.016);
            check(&rt, &expected);
            assert!(matches!(
                rt.state.forge.editor.as_ref().unwrap().page,
                super::super::editor::Page::Matrix
            ));
            assert_ne!(remove_id(&rt, 2), old);

            // A new invocation on the replacement deletes only slot 2.
            assert!(rt.accessibility_action(remove, Action::Click, None));
            rt.frame(0.016);
            populate(&mut expected, 2, false).unwrap();
            check(&rt, &expected);
        }
        Ok(())
    }

    #[test]
    fn retained_remove_preserves_surviving_focus_after_reorder() -> anyhow::Result<()> {
        for docked in [false, true] {
            for release in [false, true] {
                let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
                let mut rt = if docked {
                    mounted_slots::<580, 640>(&folder, true, &[2, 7, 16])?
                } else {
                    mounted_slots::<960, 640>(&folder, false, &[2, 7, 16])?
                };
                focus_matrix(&mut rt, "forge-matrix-16-source");
                let remove = "forge-matrix-16-route";
                let (x, y) = rt.find(remove).unwrap();
                rt.pointer_down(x + 8., y + 8.);
                rt.frame(0.016);
                let down = matrix_active(&rt, docked);
                rt.update(|s, _| {
                    populate(&mut s.forge.editor.as_mut().unwrap().draft, 2, false).unwrap();
                });
                rt.frame(0.016);
                let before = matrix_active(&rt, docked);
                let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
                assert!(route(draft, 2).is_none());
                assert!(route(draft, 7).is_some() && route(draft, 16).is_some());
                let doc = rt.state.song.doc().clone();
                let patch = draft.patch().clone();
                let revision = draft.edit_revision();
                let doc_revision = rt.state.song.ctl.document_revision();
                let undo = rt.state.song.ctl.undo_stack().undo_len();
                let redo = rt.state.song.ctl.undo_stack().redo_len();
                if release {
                    rt.pointer_up(x + 8., y + 8.);
                }
                rt.frame(0.016);
                let after = matrix_active(&rt, docked);
                rt.frame(0.016);
                let settled = matrix_active(&rt, docked);
                navigation_unchanged(&rt, &doc, &patch, revision, doc_revision, undo, redo);
                assert!(down.is_some());
                assert_eq!(before, down);
                assert_eq!(after, before);
                assert_eq!(settled, before);
                if release {
                    // A new click must still work when the last removal shrinks
                    // the panel below the scroll threshold.
                    focus_matrix(&mut rt, remove);
                    let (x, y) = rt.find(remove).unwrap();
                    rt.pointer_down(x + 8., y + 8.);
                    rt.pointer_up(x + 8., y + 8.);
                    rt.frame(0.016);
                    let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
                    assert!(route(draft, 16).is_none() && route(draft, 7).is_some());
                    assert_eq!(draft.edit_revision(), revision + 1);
                    assert_eq!(
                        matrix_active(&rt, docked).as_deref(),
                        Some("forge-matrix-add")
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn matrix_original_activation_and_reorder_focus_contract() -> anyhow::Result<()> {
        for (docked, mode) in [
            (false, "fresh"),
            (false, "instant"),
            (false, "keys"),
            (true, "fresh"),
        ] {
            let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let mut rt = if docked {
                mounted_slots::<580, 640>(&folder, true, &[2, 7, 16])?
            } else {
                mounted_slots::<960, 640>(&folder, false, &[2, 7, 16])?
            };
            let remove = "forge-matrix-16-route";
            let add = "forge-matrix-add";
            focus_matrix(
                &mut rt,
                if mode == "fresh" {
                    remove
                } else {
                    "forge-matrix-16-source"
                },
            );
            let (x, y) = rt.find(remove).unwrap();
            let state = |rt: &Runtime<Studio>| {
                let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
                (
                    draft.edit_revision(),
                    [2, 7, 16].map(|i| route(draft, i).is_some()),
                    matrix_active(rt, docked),
                )
            };
            let start = state(&rt);
            rt.pointer_down(x + 8., y + 8.);
            rt.frame(0.016);
            assert_eq!(state(&rt).2.as_deref(), Some(remove));
            if mode == "instant" {
                rt.update(|s, tx| {
                    populate(&mut s.forge.editor.as_mut().unwrap().draft, 2, false).unwrap();
                    tx.instant();
                });
                rt.frame(0.016);
            } else if mode == "keys" {
                // The pointer is still held on 16 while the keyboard removes 2.
                key(&mut rt, Key::PageUp);
                key(&mut rt, Key::PageUp);
                key(&mut rt, Key::Enter);
            }
            let before = state(&rt);
            rt.pointer_up(x + 8., y + 8.);
            rt.frame(0.016);
            let up = state(&rt);
            rt.frame(0.016);
            let next = state(&rt);
            let expected = if mode == "fresh" {
                (start.0 + 1, [true, true, false], Some(add.to_string()))
            } else {
                assert_eq!(before.1, [false, true, true], "{mode}");
                assert_eq!(before.0, start.0 + 1, "{mode}");
                assert_eq!(
                    before.2.as_deref(),
                    Some(if mode == "keys" { add } else { remove })
                );
                before
            };
            assert_eq!(up, expected, "{mode}");
            assert_eq!(next, expected, "{mode}");
        }
        Ok(())
    }
    #[test]
    fn owner_switch_retires_held_matrix_press_without_editing_the_new_owner() -> anyhow::Result<()>
    {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&folder.path().join("MatrixOwners.rizz"))?;
        let mut score = crate::Score::load(&path, true)?;
        let track_a = score.ctl.add_forge_track("Gold Finch")?;
        let track_b = score.ctl.add_forge_track("Ballast")?;
        score.reindex();
        let mut s = Studio::new(score);
        crate::forge::open_first_editor_matrix(&mut s);
        assert_eq!(
            s.forge.editor.as_ref().unwrap().draft.target().track,
            track_a
        );
        s.switch(crate::Page::Arrange);
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout.bottom_open = true;
        normalize_routes(&mut s.forge.editor.as_mut().unwrap().draft, &[2, 16]);
        let mut rt = mount_sized::<580, 640>(s);
        rt.frame(0.016);

        let target_a = rt.state.forge.editor.as_ref().unwrap().draft.target();
        let (x, y) = rt.find("forge-matrix-2-via").unwrap();
        rt.pointer_down(x + 8., y + 8.);
        rt.frame(0.016);

        rt.update(|s, _| {
            let slot = s
                .song
                .doc()
                .track(track_b)
                .unwrap()
                .native_instrument()
                .unwrap()
                .id;
            let target_b = Target {
                track: track_b,
                slot,
                revision: s.song.ctl.document_revision(),
            };
            s.forge.editor = None;
            crate::forge::editor::open(s, target_b, None);
            let editor = s.forge.editor.as_mut().unwrap();
            editor.page = crate::forge::editor::Page::Matrix;
            normalize_routes(&mut editor.draft, &[2, 16]);
        });
        rt.frame(0.016);
        let target_b = rt.state.forge.editor.as_ref().unwrap().draft.target();
        assert_ne!(target_a, target_b);
        assert_eq!(target_b.track, track_b);
        assert_eq!(rt.state.forge.dock_cursor, None);
        let before_doc = rt.state.song.doc().clone();
        let document_revision = rt.state.song.ctl.document_revision();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        let redo = rt.state.song.ctl.undo_stack().redo_len();
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let patch = draft.patch().clone();
        let revision = draft.edit_revision();

        rt.pointer_up(x + 8., y + 8.);
        rt.frame(0.016);
        assert_eq!(rt.state.forge.dock_cursor, None);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.target(), target_b);
        assert_eq!(draft.edit_revision(), revision);
        assert_eq!(draft.patch(), &patch);
        assert!(std::sync::Arc::ptr_eq(&before_doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), document_revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
        assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), redo);
        Ok(())
    }

    #[test]
    fn narrow_dock_paging_reveals_the_offscreen_focused_row() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = mounted_slots::<480, 280>(&folder, true, &[1, 2, 3, 4, 16])?;
        rt.update(|s, _| {
            let draft = &mut s.forge.editor.as_mut().unwrap().draft;
            draft.set_plain("filter1.cutoff", 1200.).unwrap();
            draft.set_plain("matrix.16.depth", 0.25).unwrap();
        });
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let document_revision = rt.state.song.ctl.document_revision();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        let redo = rt.state.song.ctl.undo_stack().redo_len();
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let patch = draft.patch().clone();
        let revision = draft.edit_revision();

        focus_matrix(&mut rt, "forge-matrix-1-depth");
        let viewport = rt.presented("forge-viewport").unwrap().0;
        let initial = rt.presented("forge-matrix-16-depth").unwrap().0;
        assert!(
            initial[1] + initial[3] > viewport[1] + viewport[3] + 1.,
            "slot 16 must begin below the narrow viewport: row {initial:?}, viewport {viewport:?}"
        );

        for expected in [2, 3, 4, 16] {
            key(&mut rt, Key::PageDown);
            let expected = format!("forge-matrix-{expected}-depth");
            assert_eq!(
                rt.state.forge.dock_cursor.as_deref(),
                Some(expected.as_str())
            );
        }
        for _ in 0..40 {
            rt.frame(0.016);
        }
        let viewport = rt.presented("forge-viewport").unwrap().0;
        let row = rt.presented("forge-matrix-16-depth").unwrap().0;
        assert!(
            row[1] >= viewport[1] - 1. && row[1] + row[3] <= viewport[1] + viewport[3] + 1.,
            "focused slot 16 row is not vertically revealed: row {row:?}, viewport {viewport:?}"
        );
        navigation_unchanged(
            &rt,
            &before,
            &patch,
            revision,
            document_revision,
            undo,
            redo,
        );

        for expected in [4, 3, 2, 1] {
            key(&mut rt, Key::PageUp);
            let expected = format!("forge-matrix-{expected}-depth");
            assert_eq!(
                rt.state.forge.dock_cursor.as_deref(),
                Some(expected.as_str())
            );
        }
        for _ in 0..40 {
            rt.frame(0.016);
        }
        let viewport = rt.presented("forge-viewport").unwrap().0;
        let row = rt.presented("forge-matrix-1-depth").unwrap().0;
        assert!(
            row[1] >= viewport[1] - 1. && row[1] + row[3] <= viewport[1] + viewport[3] + 1.,
            "focused slot 1 row is not vertically revealed: row {row:?}, viewport {viewport:?}"
        );
        navigation_unchanged(
            &rt,
            &before,
            &patch,
            revision,
            document_revision,
            undo,
            redo,
        );
        Ok(())
    }

    #[test]
    fn cancelled_drag_restores_implicit_depth_and_reused_slots_reject_old_controls()
    -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = mounted(&folder, false)?;
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let before = draft.patch().clone();
        let (x, y) = rt.find("forge-matrix-2-depth").unwrap();
        rt.pointer_down(x + 8., y + 8.);
        rt.pointer_move(x + 33., y + 8.);
        rt.frame(0.016);
        assert!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .draft
                .plain("matrix.2.depth")
                .unwrap()
                > 0.
        );
        rt.pointer_move(x + 50., y + 8.);
        rt.frame(0.016);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(rt.state.forge.controls.transaction.is_none());
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.patch(), &before);
        let old = Row {
            target: draft.target(),
            revision: draft.edit_revision(),
            slot: 2,
            t: rt.state.direction().tokens(),
            enabled: true,
        };
        assert!(old.current(&rt.state));
        let draft = &mut rt.state.forge.editor.as_mut().unwrap().draft;
        populate(draft, 2, false).unwrap();
        populate(draft, 2, true).unwrap();
        let revision = draft.edit_revision();
        assert!(!old.edit(&mut rt.state, |d| populate(d, 2, false)));
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.edit_revision(), revision);
        assert_eq!(draft.patch(), &before);
        Ok(())
    }

    #[test]
    fn matrix_edits_preserve_overrides_and_remove_only_the_selected_route() {
        let target = Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 7,
        };
        let mut d = Draft::new(
            target,
            json!({"version":1,"set":{"matrix.16.depth":0.25,"matrix.2.depth":1.},
            "route":[{"slot":2,"source":"env1","dest":"osc1.level","depth":0.1},
            {"slot":16,"source":"macro8","via":"wheel","dest":"glide.time","depth":0.7}]}),
        )
        .unwrap();
        let other = route(&d, 2).unwrap().clone();
        cycle(&mut d, 16, "source", false).unwrap();
        cycle(&mut d, 16, "dest", false).unwrap();
        let edited = route(&d, 16).unwrap();
        assert_eq!(
            edited,
            &json!({"slot":16,"source":"lfo1","via":"wheel","dest":"filter1.cutoff","depth":0.7})
        );
        assert_eq!(d.plain("matrix.16.depth"), Some(-0.5));
        populate(&mut d, 16, false).unwrap();
        assert!(d.patch()["set"].get("matrix.16.depth").is_none());
        assert_eq!(route(&d, 2), Some(&other));
        assert_eq!(d.plain("matrix.2.depth"), Some(1.));
        let deleted = d.patch().clone();
        assert!(cycle(&mut d, 16, "via", false).is_err());
        assert_eq!(d.patch(), &deleted);
        populate(&mut d, 16, true).unwrap();
        assert_eq!(d.plain("matrix.16.depth"), Some(0.));
        cycle(&mut d, 16, "via", true).unwrap();
        assert_eq!(route(&d, 16).unwrap()["via"], "macro8");
        cycle(&mut d, 16, "via", false).unwrap();
        assert!(route(&d, 16).unwrap().get("via").is_none());
    }

    #[test]
    fn accessible_route_summary_reports_signed_depth_units_and_ranges() -> anyhow::Result<()> {
        for docked in [false, true] {
            let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let mut rt = mounted(&folder, docked)?;
            rt.update(|s, _| {
                let draft = &mut s.forge.editor.as_mut().unwrap().draft;
                draft
                    .route(
                        2,
                        Some(json!({
                            "slot": 2,
                            "source": "env1",
                            "via": "lfo1",
                            "dest": "filter1.cutoff",
                            "depth": 0.5
                        })),
                    )
                    .unwrap();
                draft.set_plain("matrix.2.depth", -0.125).unwrap();
            });
            rt.frame(0.016);
            let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
            let range = travel(draft, "filter1.cutoff").expect("filter1 cutoff has a static range");
            assert!(range.starts_with("Base "), "{range}");
            assert!(range.contains("All routes "), "{range}");
            let elements = rt.elements();
            let summary = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("forge-matrix-row-2"))
                .and_then(|e| e.label.clone())
                .expect("matrix row 2 accessible summary");
            assert!(
                summary.contains("Matrix 2 route: env1 via lfo1 to filter1.cutoff."),
                "{summary}"
            );
            assert!(summary.contains("Manual -12.5%."), "{summary}");
            assert!(summary.contains("Stored depth +50.0%."), "{summary}");
            assert!(
                summary.contains(&format!("Static draft range: {range}.")),
                "{summary}"
            );
            assert!(
                summary.contains("Manual depth override is present."),
                "{summary}"
            );
            let range_summary = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("forge-matrix-2-travel"))
                .and_then(|e| e.label.clone())
                .expect("matrix row 2 static range label");
            assert_eq!(
                range_summary,
                format!("Matrix 2 static draft range: {range}.")
            );
            let stored_summary = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("forge-matrix-row-16"))
                .and_then(|e| e.label.clone())
                .expect("matrix row 16 accessible summary");
            assert!(
                stored_summary.contains("Stored route depth applies until edited."),
                "{stored_summary}"
            );
        }
        Ok(())
    }

    #[test]
    fn matrix_routes_apply_undo_redo_and_reopen_without_stale_state() -> anyhow::Result<()> {
        use rizz_dsp::forge::params::DESCRIPTORS;
        use rizz_vm::forge::modulation::SOURCES;

        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&folder.path().join("Routes.rizz"))?;
        let mut score = crate::Score::load(&path, true)?;
        let track = score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut s = Studio::new(score);
        crate::forge::open_first_editor_matrix(&mut s);
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| crate::forge::view(s, 960., 840.),
            (960., 840.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        let original_doc = rt.state.song.doc().clone();
        let original_slot = original_doc
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .clone();
        let original_revision = rt.state.song.ctl.document_revision();
        let original_undo = rt.state.song.ctl.undo_stack().undo_len();
        let initial_routes = rt.state.forge.editor.as_ref().unwrap().draft.routes().len();
        let slot = rt
            .state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .first_free_route_slot()
            .expect("free matrix slot");

        // Add through the canonical Matrix button, then edit source, via,
        // destination and signed depth through the real row controls.
        rt.click("forge-matrix-add");
        rt.frame(0.016);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        assert_eq!(draft.routes().len(), initial_routes + 1);
        let added = route(draft, slot).unwrap().clone();
        assert_eq!(added["source"], SOURCES[0]);
        assert_eq!(added["depth"].as_f64().unwrap(), 0.0);
        assert!(added.get("via").is_none());
        assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), original_revision);

        for field in ["source", "via", "dest"] {
            rt.click(&format!("forge-matrix-{slot}-{field}"));
            rt.frame(0.016);
        }
        rt.click(&format!("forge-matrix-{slot}-depth"));
        rt.frame(0.016);
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Down);
        let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
        let added = route(draft, slot).unwrap().clone();
        assert_eq!(added["source"], SOURCES[1]);
        assert_eq!(added["via"], SOURCES[0]);
        assert_eq!(added["dest"], DESCRIPTORS[1].key);
        assert_eq!(added["depth"].as_f64().unwrap(), 0.0);
        let depth_key = format!("matrix.{slot}.depth");
        let manual = draft.plain(&depth_key).expect("draft depth override");
        assert!(
            manual < 0.,
            "keyboard steps must edit signed depth: {manual}"
        );
        let expected = draft.patch().clone();
        assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), original_revision);

        // Apply publishes exactly one document revision and one history
        // entry, preserving the canonical route and signed override.
        rt.click("forge-apply");
        rt.frame(0.016);
        assert_eq!(rt.state.song.ctl.document_revision(), original_revision + 1);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), original_undo + 1);
        let applied_slot = rt
            .state
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .clone();
        let applied: serde_json::Value = serde_json::from_str(&applied_slot.patch_json)?;
        assert_eq!(applied["route"], expected["route"]);
        assert_eq!(
            applied["set"][depth_key.as_str()],
            expected["set"][depth_key.as_str()]
        );
        assert!(
            applied["set"][depth_key.as_str()].as_f64().unwrap() < 0.5,
            "negative signed depth is stored as a normalized wire value below 0.5"
        );

        // Undo restores the opened patch; redo restores the applied one.
        assert!(rt.state.song.ctl.undo()?);
        rt.state.song.reindex();
        assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
        assert_eq!(
            rt.state
                .song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument(),
            Some(&original_slot)
        );
        assert!(rt.state.song.ctl.redo()?);
        rt.state.song.reindex();
        assert_eq!(
            rt.state
                .song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument(),
            Some(&applied_slot)
        );

        // Cold reopen keeps the exact route and override.
        let saved = folder.path().join("Reopened.rizz");
        rt.state.song.ctl.save_as(&saved)?;
        drop(rt);
        let reopened = crate::Score::load(&saved, true)?;
        assert_eq!(
            reopened.doc().track(track).unwrap().native_instrument(),
            Some(&applied_slot)
        );

        // Remove through the reopened Matrix, publish, and undo to the
        // applied route and override; removal cannot touch other rows.
        let mut s2 = Studio::new(reopened);
        crate::forge::open_first_editor_matrix(&mut s2);
        let mut rt2 = Runtime::new(
            s2,
            |s: &Studio, _: &mut Cx<Studio>| crate::forge::view(s, 960., 840.),
            (960., 840.),
            Env::new(true, 1.),
        );
        rt2.frame(0.016);
        let reopened_doc = rt2.state.song.doc().clone();
        assert!(rt2.find(&format!("forge-matrix-row-{slot}")).is_some());
        rt2.click(&format!("forge-matrix-{slot}-route"));
        rt2.frame(0.016);
        let draft = &rt2.state.forge.editor.as_ref().unwrap().draft;
        assert!(route(draft, slot).is_none());
        assert!(draft.patch()["set"].get(&depth_key).is_none());
        assert_eq!(draft.routes().len(), initial_routes);
        assert!(std::sync::Arc::ptr_eq(&reopened_doc, rt2.state.song.doc()));
        rt2.click("forge-apply");
        rt2.frame(0.016);
        let removed_slot = rt2
            .state
            .song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .clone();
        let removed: serde_json::Value = serde_json::from_str(&removed_slot.patch_json)?;
        assert!(
            removed["route"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["slot"] != slot)
        );
        assert!(removed["set"].get(&depth_key).is_none());
        assert!(rt2.state.song.ctl.undo()?);
        rt2.state.song.reindex();
        assert_eq!(
            rt2.state
                .song
                .doc()
                .track(track)
                .unwrap()
                .native_instrument(),
            Some(&applied_slot)
        );
        Ok(())
    }
}
