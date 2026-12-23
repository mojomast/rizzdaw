//! Compact modulation routes (UIW26): source→destination rows are host
//! truth rendered exactly — depth signed exact, bipolar extent computed
//! per the FW3 rule that a UNIPOLAR range may not straddle the base
//! (it starts or ends exactly AT base), while bipolar extent is symmetric
//! by definition. Disabled routes render their exact supplied reason and
//! refuse edits through every path — a disabled route is not modulation
//! and is never presented as active. Add/remove are typed intents with
//! revision guard; the module never mutates the route list. Self-contained
//! behind `ModRoutesHost`.
//!
//! S1 U06 classification: deliberately unmounted in ordinary Studio. The
//! canonical Forge Matrix (`studio/forge/matrix.rs`) already edits these routes
//! through the bound `Draft` (`set_route_present`, `cycle_route`,
//! `set_route_field`, `set_plain`), the canonical slot-revision and depth-lane
//! guards, and the single Forge Apply/undo transaction. This module's model has
//! no slot/via, override, lane, destination descriptor or physical unit/base
//! conversion, and its `extent` is not Forge's source/via travel math. Mounting
//! it beside the Matrix would create a second route editor with divergent
//! semantics (and Matrix routing is not rack macro ownership). The real Matrix
//! rows expose accessible summaries with signed depths and physical ranges
//! instead.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Cx, El, Key, Phase, col, row, text};

#[derive(Clone, Debug, PartialEq)]
pub struct ModRoute {
    /// Host-supplied stable route identifier.
    pub route_id: String,
    pub source: String,
    pub destination: String,
    /// Signed depth -1..=1 exactly as the host holds it.
    pub depth: f32,
    pub bipolar: bool,
    /// Unmodulated base value of the destination, host-supplied — the
    /// extent math is meaningless without it.
    pub base: f32,
    /// Honest incapability with exact reason. A disabled route is NOT
    /// modulation — it renders inactive and refuses edits.
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModRoutesModel {
    pub key: String,
    pub routes: Vec<ModRoute>,
    /// Host-supplied creation truth: the sources/destinations a new route
    /// may truthfully connect. Empty means the host cannot create routes —
    /// no creation UI renders at all rather than a picker of inventions.
    pub available_sources: Vec<String>,
    pub available_destinations: Vec<String>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModRoutesUi {
    pub gesture_seq: u64,
    /// Creation picks: indices into the host-supplied availability lists.
    pub source_pick: usize,
    pub dest_pick: usize,
    /// In-flight pointer depth drag — in-flight only, committed exactly
    /// once at release (same anti-self-invalidation contract as UIW30b).
    pub depth_drag: Option<DepthDrag>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DepthDrag {
    pub route: String,
    pub start_depth: f32,
    pub press_x: f32,
    pub revision: u64,
    pub cur_depth: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModRoutesAction {
    /// Exact depth nudge in parameter steps.
    NudgeDepth { routes: String, route: String, delta: f32, revision: u64 },
    RemoveRoute { routes: String, route: String, revision: u64 },
    AddRoute { routes: String, source: String, destination: String, revision: u64 },
    /// Pointer press on a route row begins a depth drag.
    DepthDown { routes: String, route: String, x: f32, revision: u64 },
    DepthMove { routes: String, x: f32, revision: u64 },
    DepthUp { routes: String, revision: u64 },
    /// Cycle the creation picks through host-supplied availability.
    CycleSource { routes: String, dir: i32 },
    CycleDest { routes: String, dir: i32 },
    /// Confirm creation from the current picks.
    CreateFromPicks { routes: String, revision: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModRoutesIntent {
    DepthSet { routes: String, route: String, depth: f32, gesture_id: u64 },
    RemoveRequested { routes: String, route: String, gesture_id: u64 },
    AddRequested { routes: String, source: String, destination: String, gesture_id: u64 },
}

pub trait ModRoutesHost {
    fn mod_routes_ui(&self) -> &ModRoutesUi;
    fn mod_routes_ui_mut(&mut self) -> &mut ModRoutesUi;
    fn mod_routes_model(&self, key: &str) -> Option<&ModRoutesModel>;
    fn emit_mod_routes(&mut self, intent: ModRoutesIntent);
}

/// Exact modulation extent per the FW3 rule: unipolar output may not
/// straddle the base — positive depth spans [base, base+depth], negative
/// depth spans [base+depth, base] (touching base exactly). Bipolar is
/// symmetric [base−|depth|, base+|depth|]. Returns (low, high).
pub fn extent(route: &ModRoute) -> (f32, f32) {
    if route.bipolar {
        let d = route.depth.abs();
        (route.base - d, route.base + d)
    } else if route.depth >= 0.0 {
        (route.base, route.base + route.depth)
    } else {
        (route.base + route.depth, route.base)
    }
}

pub fn reduce<S: ModRoutesHost>(s: &mut S, action: ModRoutesAction) -> Vec<ModRoutesIntent> {
    match action {
        ModRoutesAction::NudgeDepth { routes, route, delta, revision } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            let Some(r) = model.routes.iter().find(|r| r.route_id == route) else { return vec![] };
            if r.disabled_reason.is_some() {
                return vec![]; // disabled routes refuse edits
            }
            let depth = (r.depth + delta).clamp(-1.0, 1.0);
            let ui = s.mod_routes_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![ModRoutesIntent::DepthSet { routes, route, depth, gesture_id: id }]
        }
        ModRoutesAction::RemoveRoute { routes, route, revision } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            if !model.routes.iter().any(|r| r.route_id == route) {
                return vec![];
            }
            let ui = s.mod_routes_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![ModRoutesIntent::RemoveRequested { routes, route, gesture_id: id }]
        }
        ModRoutesAction::AddRoute { routes, source, destination, revision } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            // No fake modulation: a duplicate source→destination pair is
            // not a new route.
            if model.routes.iter().any(|r| r.source == source && r.destination == destination) {
                return vec![];
            }
            let ui = s.mod_routes_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![ModRoutesIntent::AddRequested { routes, source, destination, gesture_id: id }]
        }
        ModRoutesAction::DepthDown { routes, route, x, revision } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            let Some(r) = model.routes.iter().find(|r| r.route_id == route) else { return vec![] };
            if r.disabled_reason.is_some() {
                return vec![]; // disabled routes refuse every edit path
            }
            s.mod_routes_ui_mut().depth_drag = Some(DepthDrag {
                route,
                start_depth: r.depth,
                press_x: x,
                revision,
                cur_depth: r.depth,
            });
            vec![]
        }
        ModRoutesAction::DepthMove { routes, x, revision } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            if model.revision != revision {
                s.mod_routes_ui_mut().depth_drag = None; // stale gesture dies
                return vec![];
            }
            let Some(drag) = s.mod_routes_ui().depth_drag.clone() else { return vec![] };
            if drag.revision != revision {
                s.mod_routes_ui_mut().depth_drag = None;
                return vec![];
            }
            // 200pt of horizontal drag spans the full -1..=1 depth range.
            let depth = (drag.start_depth + (x - drag.press_x) / 100.0).clamp(-1.0, 1.0);
            if let Some(d) = s.mod_routes_ui_mut().depth_drag.as_mut() {
                d.cur_depth = depth;
            }
            vec![]
        }
        ModRoutesAction::DepthUp { routes, revision } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            let Some(drag) = s.mod_routes_ui().depth_drag.clone() else { return vec![] };
            if drag.revision != revision || model.revision != revision {
                s.mod_routes_ui_mut().depth_drag = None;
                return vec![]; // stale gesture commits nothing
            }
            let base = model.routes.iter().find(|r| r.route_id == drag.route).map(|r| r.depth);
            let ui = s.mod_routes_ui_mut();
            ui.depth_drag = None;
            match base {
                Some(b) if drag.cur_depth != b => {
                    ui.gesture_seq += 1;
                    let id = ui.gesture_seq;
                    vec![ModRoutesIntent::DepthSet { routes, route: drag.route, depth: drag.cur_depth, gesture_id: id }]
                }
                _ => vec![], // no-op drag commits nothing
            }
        }
        ModRoutesAction::CycleSource { routes, dir } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            let n = model.available_sources.len();
            if n == 0 {
                return vec![];
            }
            let ui = s.mod_routes_ui_mut();
            ui.source_pick = (ui.source_pick as i32 + dir).rem_euclid(n as i32) as usize;
            vec![]
        }
        ModRoutesAction::CycleDest { routes, dir } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            let n = model.available_destinations.len();
            if n == 0 {
                return vec![];
            }
            let ui = s.mod_routes_ui_mut();
            ui.dest_pick = (ui.dest_pick as i32 + dir).rem_euclid(n as i32) as usize;
            vec![]
        }
        ModRoutesAction::CreateFromPicks { routes, revision } => {
            let Some(model) = s.mod_routes_model(&routes) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            let ui = s.mod_routes_ui();
            let (Some(source), Some(destination)) = (
                model.available_sources.get(ui.source_pick),
                model.available_destinations.get(ui.dest_pick),
            ) else { return vec![] };
            let (source, destination) = (source.clone(), destination.clone());
            reduce(s, ModRoutesAction::AddRoute { routes, source, destination, revision })
        }
    }
}

pub fn dispatch_mod_routes<S: ModRoutesHost>(s: &mut S, action: ModRoutesAction) {
    for intent in reduce(s, action) {
        s.emit_mod_routes(intent);
    }
}

/// Responsive layout contract: the host states its width budget and the
/// rows restructure to fit — compact rows stack the physical identity
/// (source → destination, never truncated) above the exact signed depth
/// and extent line, so truth is never elided at any width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModRoutesLayout {
    Wide,
    Compact,
}

impl ModRoutesLayout {
    /// Rows need roughly 340pt for one line at caption scale; narrower
    /// hosts get the stacked compact form.
    pub fn for_width(width: f32) -> Self {
        if width < 340.0 { Self::Compact } else { Self::Wide }
    }
}

pub fn view<S: ModRoutesHost + 'static>(_s: &S, _cx: &mut Cx<S>, t: Tokens, model: &ModRoutesModel, layout: ModRoutesLayout) -> El {
    let key = format!("wui-mod-{}", model.key);
    let rkey = model.key.clone();
    let revision = model.revision;

    let mut panel = col()
        .key(key.clone())
        .role("group")
        .label("Modulation routes")
        .gap(S1);

    if model.routes.is_empty() {
        panel = panel.child(
            text("No modulation routes.")
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-empty")),
        );
    }

    for (i, route) in model.routes.iter().enumerate() {
        let (lo, hi) = extent(route);
        let extent_text = format!("[{:+.2}, {:+.2}]", lo, hi);
        // Physical identity is never truncated — source/destination are
        // the exact host names at every width. Compact layout stacks the
        // identity line above the signed depth/extent detail line.
        let identity = format!("{} → {}", route.source, route.destination);
        let detail = match &route.disabled_reason {
            Some(reason) => format!("inactive: {reason}"),
            None => format!(
                "depth {:+.2}{} extent {}",
                route.depth,
                if route.bipolar { " bipolar" } else { "" },
                extent_text,
            ),
        };
        let compact = layout == ModRoutesLayout::Compact;
        let label = if compact {
            identity.clone()
        } else {
            match &route.disabled_reason {
                Some(_) => format!("{identity} — {detail}"),
                None => format!("{identity} {detail}"),
            }
        };
        let active = route.disabled_reason.is_none();
        let rid = route.route_id.clone();
        let rkey2 = rkey.clone();
        // Compact stacks vertically: identity line above the exact
        // signed depth/extent detail line — nothing elided.
        let mut rowel = if compact {
            col()
        } else {
            row()
        }
        .key(format!("{key}-route-{}", route.route_id))
        .child(
            text(label)
                .font(CAPTION)
                .color(if active { t.text } else { t.secondary })
                .key(format!("{key}-label-{i}")),
        );
        if compact {
            rowel = rowel.child(
                text(detail.clone())
                    .font(CAPTION)
                    .color(if active { t.accent } else { t.secondary })
                    .key(format!("{key}-detail-{i}")),
            );
        }
        let rid_drag = route.route_id.clone();
        let rid_rm = route.route_id.clone();
        let rid_btn = route.route_id.clone();
        let rkey_drag = rkey.clone();
        let rkey_rm = rkey.clone();
        let rkey_btn = rkey.clone();
        if active {
            rowel = rowel
                .focusable(true)
                .role("slider")
                .label(format!("mod depth {} to {}", route.source, route.destination))
                .a11y_value(format!("{:+.2}", route.depth))
                .range_value(route.depth as f64, -1.0, 1.0)
                .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| {
                    let live = match s.mod_routes_model(&rkey_drag) {
                        Some(m) => m.revision,
                        None => return,
                    };
                    match d.phase {
                        Phase::Down => dispatch_mod_routes(s, ModRoutesAction::DepthDown {
                            routes: rkey_drag.clone(), route: rid_drag.clone(), x: d.x, revision: live,
                        }),
                        Phase::Move => dispatch_mod_routes(s, ModRoutesAction::DepthMove {
                            routes: rkey_drag.clone(), x: d.x, revision: live,
                        }),
                        Phase::Up => dispatch_mod_routes(s, ModRoutesAction::DepthUp {
                            routes: rkey_drag.clone(), revision: live,
                        }),
                    }
                })
                .on_key_preview(move |s: &mut S, ev, _tx| {
                    let fine = ev.mods.shift;
                    let step = if fine { 0.01 } else { 0.1 };
                    let live = match s.mod_routes_model(&rkey2) {
                        Some(m) => m.revision,
                        None => return false,
                    };
                    match ev.key {
                        Key::Right => {
                            dispatch_mod_routes(s, ModRoutesAction::NudgeDepth {
                                routes: rkey2.clone(), route: rid.clone(), delta: step, revision: live,
                            });
                            true
                        }
                        Key::Left => {
                            dispatch_mod_routes(s, ModRoutesAction::NudgeDepth {
                                routes: rkey2.clone(), route: rid.clone(), delta: -step, revision: live,
                            });
                            true
                        }
                        // Keyboard remove: Delete/Backspace on the focused row.
                        Key::Delete | Key::Backspace => {
                            dispatch_mod_routes(s, ModRoutesAction::RemoveRoute {
                                routes: rkey_rm.clone(), route: rid_rm.clone(), revision: live,
                            });
                            true
                        }
                        _ => false,
                    }
                });
            // Per-row remove button: pointer path, exact route identity.
            rowel = rowel.child(
                row()
                    .key(format!("{key}-rm-{}", route.route_id))
                    .focusable(true)
                    .role("button")
                    .label(format!("remove route {} to {}", route.source, route.destination))
                    .child(text("×").font(CAPTION).color(t.danger).key(format!("{key}-rm-label-{i}")))
                    .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                        let live = match s.mod_routes_model(&rkey_btn) {
                            Some(m) => m.revision,
                            None => return,
                        };
                        dispatch_mod_routes(s, ModRoutesAction::RemoveRoute {
                            routes: rkey_btn.clone(), route: rid_btn.clone(), revision: live,
                        });
                    }),
            );
        }
        panel = panel.child(rowel);
    }

    // Creation row: ONLY when the host supplies availability truth. The
    // picks are exact indices into host-supplied lists — never free text.
    if !model.available_sources.is_empty() && !model.available_destinations.is_empty() {
        let ui = _s.mod_routes_ui();
        let source = model.available_sources.get(ui.source_pick).cloned().unwrap_or_default();
        let dest = model.available_destinations.get(ui.dest_pick).cloned().unwrap_or_default();
        let rkey_cs = rkey.clone();
        let rkey_cd = rkey.clone();
        let rkey_cs2 = rkey.clone();
        let rkey_cd2 = rkey.clone();
        let rkey_add = rkey.clone();
        let rkey_add2 = rkey.clone();
        let cycle_btn = |label: String, bkey: String, action: fn() -> ModRoutesAction| {
            (label, bkey, action)
        };
        let _ = cycle_btn;
        panel = panel.child(
            row()
                .key(format!("{key}-create"))
                .gap(S1)
                .child(
                    row()
                        .key(format!("{key}-cyc-src"))
                        .focusable(true)
                        .role("button")
                        .label(format!("cycle source, now {source}"))
                        .child(text(format!("src: {source}")).font(CAPTION).color(t.accent).key(format!("{key}-cyc-src-label")))
                        .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                            dispatch_mod_routes(s, ModRoutesAction::CycleSource { routes: rkey_cs.clone(), dir: 1 });
                        })
                        .on_key_preview(move |s: &mut S, ev, _tx| {
                            let dir = match ev.key {
                                Key::Right => 1,
                                Key::Left => -1,
                                Key::Enter => 1,
                                _ => return false,
                            };
                            dispatch_mod_routes(s, ModRoutesAction::CycleSource { routes: rkey_cs2.clone(), dir });
                            true
                        }),
                )
                .child(
                    row()
                        .key(format!("{key}-cyc-dest"))
                        .focusable(true)
                        .role("button")
                        .label(format!("cycle destination, now {dest}"))
                        .child(text(format!("dest: {dest}")).font(CAPTION).color(t.accent).key(format!("{key}-cyc-dest-label")))
                        .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                            dispatch_mod_routes(s, ModRoutesAction::CycleDest { routes: rkey_cd.clone(), dir: 1 });
                        })
                        .on_key_preview(move |s: &mut S, ev, _tx| {
                            let dir = match ev.key {
                                Key::Right => 1,
                                Key::Left => -1,
                                Key::Enter => 1,
                                _ => return false,
                            };
                            dispatch_mod_routes(s, ModRoutesAction::CycleDest { routes: rkey_cd2.clone(), dir });
                            true
                        }),
                )
                .child(
                    row()
                        .key(format!("{key}-add"))
                        .focusable(true)
                        .role("button")
                        .label(format!("add route {source} to {dest}"))
                        .child(text("+ add").font(CAPTION).color(t.accent).key(format!("{key}-add-label")))
                        .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                            let live = match s.mod_routes_model(&rkey_add) {
                                Some(m) => m.revision,
                                None => return,
                            };
                            dispatch_mod_routes(s, ModRoutesAction::CreateFromPicks { routes: rkey_add.clone(), revision: live });
                        })
                        .on_key_preview(move |s: &mut S, ev, _tx| {
                            if ev.key != Key::Enter {
                                return false;
                            }
                            let live = match s.mod_routes_model(&rkey_add2) {
                                Some(m) => m.revision,
                                None => return false,
                            };
                            dispatch_mod_routes(s, ModRoutesAction::CreateFromPicks { routes: rkey_add2.clone(), revision: live });
                            true
                        }),
                ),
        );
    }
    let _ = revision;
    panel
}
