//! Pure state machine, gesture rules, value parsing, search, disambiguation,
//! and virtual row layout planning for the plugin parameter knob panel.
//!
//! This module contains no drawing code and no dependency on `rizz_core` or
//! the Studio controller. Hosts provide a read-only [`EffectSnapshot`] and
//! drain queued [`Intent`] values produced by input handlers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Logical vertical drag distance (in points) for a full 0..1 sweep at normal speed.
pub const COARSE_DRAG_PX: f64 = 200.0;

/// Precision multiplier applied while Ctrl is held during a drag (10x finer).
pub const FINE_MULTIPLIER: f64 = 10.0;

/// Vertical drag travel (in points) required to break out of the default-value rest.
pub const DETENT_ESCAPE_PX: f64 = 12.0;

/// Minimum change required before emitting a `Set` intent.
const VALUE_EPSILON: f64 = 1e-12;

/// Unique host address for a parameter at a specific selection generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Address {
    pub target: u128,
    pub instance: u128,
    pub param: u32,
    pub generation: u64,
}

/// Lifecycle state of the inspected plugin effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffectStatus {
    Live,
    Bypassed,
    Restarting,
    Offline(String),
}

impl EffectStatus {
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Live)
    }

    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Offline(_))
    }

    pub fn badge_label(&self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Bypassed => "Bypassed",
            Self::Restarting => "Restarting",
            Self::Offline(_) => "Offline",
        }
    }
}

/// Read-only snapshot of a single plugin parameter supplied by the host.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamSnapshot {
    pub id: u32,
    pub name: String,
    pub module: String,
    pub normalized: Option<f64>,
    pub default: Option<f64>,
    pub value_text: Option<String>,
    pub step_count: Option<u32>,
    pub read_only: bool,
    pub automated: bool,
}

impl ParamSnapshot {
    pub fn is_editable(&self) -> bool {
        !self.read_only && self.normalized.is_some_and(f64::is_finite)
    }

    pub fn is_toggle(&self) -> bool {
        self.step_count == Some(2)
    }

    /// Number of discrete steps when the parameter is stepped (`>= 2`).
    pub fn discrete_steps(&self) -> Option<u32> {
        self.step_count.filter(|&n| n >= 2)
    }

    /// Clamps `normalized` into `0.0..=1.0`, normalizes `-0.0`, and snaps to
    /// whole steps when stepped.
    pub fn quantize(&self, normalized: f64) -> f64 {
        let clamped = if normalized.is_finite() {
            normalize_unit(normalized)
        } else {
            self.normalized
                .filter(|v| v.is_finite())
                .map_or(0.0, normalize_unit)
        };
        if let Some(steps) = self.discrete_steps() {
            let max_idx = (steps - 1) as f64;
            normalize_unit((clamped * max_idx).round() / max_idx)
        } else {
            clamped
        }
    }

    /// Single whole-step delta for stepped parameters.
    pub fn step_delta(&self) -> Option<f64> {
        self.discrete_steps().map(|n| 1.0 / (n - 1) as f64)
    }
}

/// Read-only snapshot of the currently selected plugin effect.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectSnapshot {
    pub target: u128,
    pub instance: u128,
    pub generation: u64,
    pub track_name: String,
    pub effect_name: String,
    pub status: EffectStatus,
    /// `None` if the plugin has no native window, `Some(open)` otherwise.
    pub editor: Option<bool>,
    pub last_touched: Option<u32>,
    pub params: Arc<[ParamSnapshot]>,
}

impl EffectSnapshot {
    pub fn address(&self, param: u32) -> Address {
        Address {
            target: self.target,
            instance: self.instance,
            param,
            generation: self.generation,
        }
    }

    pub fn param(&self, id: u32) -> Option<&ParamSnapshot> {
        self.params.iter().find(|p| p.id == id)
    }
}

/// Typed host intents queued by input handlers and drained by the host.
#[derive(Clone, Debug, PartialEq)]
pub enum Intent {
    Begin {
        at: Address,
        label: String,
    },
    Set {
        at: Address,
        normalized: f64,
    },
    Commit {
        at: Address,
    },
    Cancel {
        at: Address,
        restore: f64,
    },
    OpenEditor {
        target: u128,
        instance: u128,
        generation: u64,
        open: bool,
    },
}

/// Keyboard stepping keys that open a held gesture committed on release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepKey {
    Up,
    Right,
    Down,
    Left,
    PageUp,
    PageDown,
}

impl StepKey {
    fn sign(self) -> f64 {
        match self {
            Self::Up | Self::Right | Self::PageUp => 1.0,
            Self::Down | Self::Left | Self::PageDown => -1.0,
        }
    }

    fn is_page(self) -> bool {
        matches!(self, Self::PageUp | Self::PageDown)
    }
}

/// Actions offered in a parameter's right-click / keyboard context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    TypeInValue,
    ResetToDefault,
    CopyValue,
    PasteValue,
    TogglePin,
}

/// One rendered row inside the parameter context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub action: MenuAction,
    pub key: &'static str,
    pub label: &'static str,
    pub enabled: bool,
}

/// Open state for the parameter context menu.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextMenuState {
    pub at: Address,
    pub anchor: [f32; 2],
    pub cursor: usize,
    pub return_focus: String,
}

/// Open state for the "Type in value" dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeEntryState {
    pub at: Address,
    pub param_name: String,
    pub current_hint: String,
    pub return_focus: String,
    pub error: Option<String>,
}

/// Origin of an active gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureSource {
    Pointer,
    Keyboard { key: StepKey },
}

/// Live in-flight gesture owned by the inspector.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveGesture {
    pub at: Address,
    pub start_value: f64,
    pub raw_value: f64,
    pub current_value: f64,
    pub last_emitted: f64,
    pub source: GestureSource,
    pub last_dy: f32,
    pub in_detent: bool,
    pub detent_accum_px: f64,
    pub default_norm: Option<f64>,
    pub step_count: Option<u32>,
}

/// Disambiguated labels for a parameter so duplicate names stay distinct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParamLabel {
    pub screen: String,
    pub accessible: String,
}

/// One virtualized row in the parameter list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayRow {
    SectionHeader {
        key: String,
        title: String,
        count: usize,
    },
    KnobRow {
        key: String,
        param_ids: Vec<u32>,
    },
}

impl DisplayRow {
    pub const SECTION_HEIGHT: f32 = 26.0;
    pub const KNOB_ROW_HEIGHT: f32 = 104.0;

    pub fn key(&self) -> &str {
        match self {
            Self::SectionHeader { key, .. } | Self::KnobRow { key, .. } => key,
        }
    }

    pub fn height(&self) -> f32 {
        match self {
            Self::SectionHeader { .. } => Self::SECTION_HEIGHT,
            Self::KnobRow { .. } => Self::KNOB_ROW_HEIGHT,
        }
    }
}

/// Planned virtual rows and flat keyboard navigation order for a snapshot.
#[derive(Clone, Debug, Default)]
pub struct DisplayPlan {
    pub rows: Vec<DisplayRow>,
    pub ordered_params: Vec<u32>,
    pub param_row_key: HashMap<u32, String>,
    pub param_index: HashMap<u32, usize>,
    pub structure_hash: u64,
}

/// Normalizes empty or whitespace-only module names to `"General"` so grouping
/// and disambiguation treat unnamed and `"General"` parameters consistently.
pub fn normalized_module_name(module: &str) -> &str {
    let trimmed = module.trim();
    if trimmed.is_empty() {
        "General"
    } else {
        trimmed
    }
}

/// Formats a normalized value in `0..=1` as an explicitly marked normalized percentage.
pub fn format_normalized_pct(normalized: f64) -> String {
    let pct = if normalized.is_finite() {
        normalize_unit(normalized) * 100.0
    } else {
        0.0
    };
    format!("{pct:.1}% (norm)")
}

/// Parses typed parameter input: accepts either a percentage (`"50%"`) or a
/// normalized value in `0..=1` (`"0.5"`). Refuses units such as `"-6 dB"` with
/// a clear explanation.
pub fn parse_typed_value(input: &str) -> Result<f64, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter a percentage (0%–100%) or a number from 0 to 1.".to_owned());
    }

    if let Some(pct_body) = trimmed.strip_suffix('%') {
        let num_str = pct_body.trim();
        let value: f64 = num_str.parse().map_err(|_| {
            if num_str.chars().any(char::is_alphabetic) {
                format!(
                    "Units in \"{trimmed}\" are not supported yet — enter a percentage (e.g. 50%) or a 0 to 1 number (e.g. 0.5)."
                )
            } else {
                format!("Could not parse \"{trimmed}\" as a percentage (e.g. 50%).")
            }
        })?;
        if !value.is_finite() {
            return Err("Value must be a finite number.".to_owned());
        }
        if !(0.0..=100.0).contains(&value) {
            return Err(format!("Percentage {value}% is outside 0%..=100%."));
        }
        return Ok(normalize_unit(value / 100.0));
    }

    match trimmed.parse::<f64>() {
        Ok(value) => {
            if !value.is_finite() {
                return Err("Value must be a finite number.".to_owned());
            }
            if !(0.0..=1.0).contains(&value) {
                return Err(format!(
                    "Value {value} is outside 0..=1. Add % for a percentage."
                ));
            }
            Ok(normalize_unit(value))
        }
        Err(_) => {
            if trimmed.chars().any(char::is_alphabetic) {
                Err(format!(
                    "Units such as \"{trimmed}\" are not supported yet — enter a percentage (e.g. 50%) or a 0 to 1 number (e.g. 0.5)."
                ))
            } else {
                Err(format!(
                    "Could not parse \"{trimmed}\" — enter a percentage (e.g. 50%) or a 0 to 1 number (e.g. 0.5)."
                ))
            }
        }
    }
}

/// Case-insensitive substring search matching parameter name, module, or ID.
pub fn param_matches_search(param: &ParamSnapshot, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let q_lower = q.to_lowercase();
    let mod_display = normalized_module_name(&param.module);
    param.name.to_lowercase().contains(&q_lower)
        || param.module.to_lowercase().contains(&q_lower)
        || mod_display.to_lowercase().contains(&q_lower)
        || param.id.to_string().contains(&q_lower)
}

/// Computes distinct screen and accessible labels for every unique parameter ID.
///
/// Unique names are kept as-is. Duplicate names in different modules add the
/// normalized module name; duplicate names within the same normalized module
/// (including `""` and `"General"`) add the parameter ID. Duplicate parameter
/// IDs follow first-wins semantics to match [`EffectSnapshot::param`].
pub fn compute_disambiguation(params: &[ParamSnapshot]) -> HashMap<u32, ParamLabel> {
    let mut seen_ids: HashSet<u32> = HashSet::with_capacity(params.len());
    let unique: Vec<&ParamSnapshot> = params.iter().filter(|p| seen_ids.insert(p.id)).collect();

    let mut by_name: HashMap<&str, usize> = HashMap::new();
    let mut by_name_mod: HashMap<(&str, &str), usize> = HashMap::new();
    for p in &unique {
        let mod_display = normalized_module_name(&p.module);
        *by_name.entry(p.name.as_str()).or_insert(0) += 1;
        *by_name_mod
            .entry((p.name.as_str(), mod_display))
            .or_insert(0) += 1;
    }

    let mut labels = HashMap::with_capacity(unique.len());
    for p in unique {
        let name_count = by_name.get(p.name.as_str()).copied().unwrap_or(0);
        let mod_display = normalized_module_name(&p.module);
        let label = if name_count <= 1 {
            ParamLabel {
                screen: p.name.clone(),
                accessible: p.name.clone(),
            }
        } else {
            let same_mod_count = by_name_mod
                .get(&(p.name.as_str(), mod_display))
                .copied()
                .unwrap_or(0);
            if same_mod_count <= 1 {
                let text = format!("{} ({mod_display})", p.name);
                ParamLabel {
                    screen: text.clone(),
                    accessible: text,
                }
            } else {
                ParamLabel {
                    screen: format!("{} #{}", p.name, p.id),
                    accessible: format!("{} ({mod_display}, #{})", p.name, p.id),
                }
            }
        };
        labels.insert(p.id, label);
    }
    labels
}

/// Builds the virtualized row plan: pinned parameters first, then remaining
/// parameters grouped by normalized module in first-seen order.
///
/// Duplicate parameter IDs are deduplicated first-wins to keep element keys
/// and keyboard navigation order strictly unique.
pub fn build_display_rows(
    snap: &EffectSnapshot,
    query: &str,
    pinned_ids: &[u32],
    cols: usize,
) -> DisplayPlan {
    let cols = cols.max(1);
    let mut plan = DisplayPlan::default();

    let mut seen_ids: HashSet<u32> = HashSet::with_capacity(snap.params.len());
    let mut matching: Vec<&ParamSnapshot> = Vec::new();
    for (idx, p) in snap.params.iter().enumerate() {
        if !seen_ids.insert(p.id) {
            continue;
        }
        plan.param_index.insert(p.id, idx);
        if param_matches_search(p, query) {
            matching.push(p);
        }
    }
    if matching.is_empty() {
        plan.structure_hash = compute_rows_structure_hash(&plan.rows);
        return plan;
    }

    let matching_by_id: HashMap<u32, &ParamSnapshot> =
        matching.iter().map(|&p| (p.id, p)).collect();

    let mut pinned_matching = Vec::new();
    let mut pinned_set = HashSet::new();
    for &id in pinned_ids {
        if matching_by_id.contains_key(&id) && pinned_set.insert(id) {
            pinned_matching.push(id);
        }
    }

    let mut push_group = |section_slug: &str, title: String, ids: Vec<u32>| {
        if ids.is_empty() {
            return;
        }
        plan.rows.push(DisplayRow::SectionHeader {
            key: format!("awk-sec-{section_slug}"),
            title,
            count: ids.len(),
        });
        for (chunk_idx, chunk) in ids.chunks(cols).enumerate() {
            let row_key = format!("awk-row-{section_slug}-{chunk_idx}");
            for &id in chunk {
                plan.ordered_params.push(id);
                plan.param_row_key.insert(id, row_key.clone());
            }
            plan.rows.push(DisplayRow::KnobRow {
                key: row_key,
                param_ids: chunk.to_vec(),
            });
        }
    };

    if !pinned_matching.is_empty() {
        push_group("pinned", "Pinned".to_owned(), pinned_matching);
    }

    let mut module_order: Vec<&str> = Vec::new();
    let mut by_module: HashMap<&str, Vec<u32>> = HashMap::new();
    for p in matching {
        if pinned_set.contains(&p.id) {
            continue;
        }
        let mod_name = normalized_module_name(&p.module);
        by_module
            .entry(mod_name)
            .or_insert_with(|| {
                module_order.push(mod_name);
                Vec::new()
            })
            .push(p.id);
    }

    for (mod_idx, mod_name) in module_order.into_iter().enumerate() {
        if let Some(ids) = by_module.remove(mod_name) {
            push_group(&format!("mod-{mod_idx}"), mod_name.to_owned(), ids);
        }
    }

    plan.structure_hash = compute_rows_structure_hash(&plan.rows);
    plan
}

/// Stable element key for a parameter control.
pub fn knob_key(param_id: u32) -> String {
    format!("awk-param-{param_id}")
}

/// Interaction state owned by the plugin parameter inspector.
#[derive(Clone, Debug, Default)]
pub struct InspectorState {
    pending_intents: Vec<Intent>,
    gesture: Option<ActiveGesture>,
    aborted_pointer_press: bool,
    /// Keys whose held gesture was cancelled: their auto-repeats stay ignored until
    /// release, so they cannot start a new gesture on whatever is selected now.
    suppressed_keys: Vec<StepKey>,
    pins: HashMap<u128, Vec<u32>>,
    copied_value: Option<f64>,
    pub hovered_param: Option<u32>,
    pub focused_param: Option<u32>,
    pub context_menu: Option<ContextMenuState>,
    pub type_entry: Option<TypeEntryState>,
    /// Permanent text buffers (never inside `Option`) so Rune's `on_edit`
    /// focus-off writes stay valid after cancellation.
    pub entry_edit: rune::TextEdit,
    pub search_edit: rune::TextEdit,
}

impl InspectorState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drains all queued host intents in FIFO order.
    pub fn drain_intents(&mut self) -> Vec<Intent> {
        std::mem::take(&mut self.pending_intents)
    }

    /// Inspects queued intents without draining them.
    pub fn pending_intents(&self) -> &[Intent] {
        &self.pending_intents
    }

    pub fn active_gesture(&self) -> Option<&ActiveGesture> {
        self.gesture.as_ref()
    }

    pub fn copied_value(&self) -> Option<f64> {
        self.copied_value
    }

    pub fn pinned_for(&self, instance: u128) -> &[u32] {
        self.pins.get(&instance).map_or(&[], Vec::as_slice)
    }

    pub fn is_pinned(&self, instance: u128, param_id: u32) -> bool {
        self.pinned_for(instance).contains(&param_id)
    }

    pub fn toggle_pin(&mut self, instance: u128, param_id: u32) {
        let list = self.pins.entry(instance).or_default();
        if let Some(pos) = list.iter().position(|&id| id == param_id) {
            list.remove(pos);
        } else {
            list.push(param_id);
        }
    }

    pub fn search_query(&self) -> &str {
        &self.search_edit.text
    }

    pub fn clear_search(&mut self) {
        self.search_edit.replace_text("");
    }

    /// Displayed normalized value for a parameter. During an active gesture on
    /// this parameter, the user's in-flight value takes precedence over any
    /// concurrent outside change (Rule 4).
    pub fn displayed_normalized(
        &self,
        snap: &EffectSnapshot,
        param: &ParamSnapshot,
    ) -> Option<f64> {
        if let Some(g) = &self.gesture
            && g.at == snap.address(param.id)
        {
            return Some(normalize_unit(g.current_value));
        }
        param
            .normalized
            .filter(|v| v.is_finite())
            .map(normalize_unit)
    }

    /// Whether an open "Type in value" dialog still targets a live, editable
    /// parameter on `snapshot` (used by the overlay to avoid showing a stale
    /// dialog if a host updates its snapshot without calling [`Self::reconcile`]).
    pub fn is_type_entry_valid(&self, snapshot: Option<&EffectSnapshot>) -> bool {
        self.type_entry
            .as_ref()
            .is_some_and(|entry| is_addr_editable(entry.at, snapshot))
    }

    /// Displayed value text for a parameter. Uses the host's value text verbatim
    /// whenever it corresponds to the displayed value; otherwise shows the
    /// normalized percentage marked as normalized (never inventing a unit).
    pub fn displayed_value_text(&self, snap: &EffectSnapshot, param: &ParamSnapshot) -> String {
        let shown = self.displayed_normalized(snap, param);
        let gesture_override = self.gesture.as_ref().is_some_and(|g| {
            g.at == snap.address(param.id)
                && param
                    .normalized
                    .is_none_or(|host_v| (host_v - g.current_value).abs() > 1e-6)
        });
        if !gesture_override && let Some(text) = &param.value_text {
            return text.clone();
        }
        match shown {
            Some(v) => format_normalized_pct(v),
            None => "—".to_owned(),
        }
    }

    /// Reconciles active gestures and popups against the latest host snapshot.
    ///
    /// Enforces Rule 2: if target, instance, or generation changed, the
    /// parameter vanished or became read-only, or the effect stopped being
    /// live during a gesture, emits exactly one `Cancel` for the old address
    /// and suppresses any further output from the in-flight pointer press.
    pub fn reconcile(&mut self, snapshot: Option<&EffectSnapshot>) {
        if let Some(g) = &self.gesture
            && !is_addr_editable(g.at, snapshot)
        {
            let old = self.gesture.take().expect("gesture checked above");
            self.suppress_held_input(old.source);
            self.pending_intents.push(Intent::Cancel {
                at: old.at,
                restore: old.start_value,
            });
        }

        if let Some(menu) = &self.context_menu
            && !is_addr_present(menu.at, snapshot)
        {
            self.context_menu = None;
        } else if self.context_menu.is_some() {
            self.snap_menu_cursor_to_enabled(snapshot);
        }

        if let Some(entry) = &self.type_entry
            && !is_addr_editable(entry.at, snapshot)
        {
            self.type_entry = None;
        }

        if let Some(snap) = snapshot {
            if let Some(hovered) = self.hovered_param
                && snap.param(hovered).is_none()
            {
                self.hovered_param = None;
            }
            if let Some(focused) = self.focused_param
                && snap.param(focused).is_none()
            {
                self.focused_param = None;
            }
        } else {
            self.hovered_param = None;
            self.focused_param = None;
        }
    }

    /// Ignores the rest of a press whose gesture was cancelled, until it is released.
    fn suppress_held_input(&mut self, source: GestureSource) {
        match source {
            GestureSource::Pointer => self.aborted_pointer_press = true,
            GestureSource::Keyboard { key } => self.suppressed_keys.push(key),
        }
    }

    /// Starts a pointer press on a rotary parameter, or performs an Alt+click
    /// reset in one undo step.
    pub fn pointer_down(&mut self, snapshot: Option<&EffectSnapshot>, param_id: u32, alt: bool) {
        self.reconcile(snapshot);
        if self.gesture.is_some() || self.type_entry.is_some() {
            return;
        }
        self.aborted_pointer_press = false;
        self.context_menu = None;
        let Some((snap, param)) = editable_param(snapshot, param_id) else {
            return;
        };

        if alt {
            self.aborted_pointer_press = true;
            self.reset_to_default(snapshot, param_id);
            return;
        }

        let Some(raw_start) = param.normalized.filter(|v| v.is_finite()) else {
            return;
        };
        let start = param.quantize(raw_start);
        let at = snap.address(param_id);
        self.pending_intents.push(Intent::Begin {
            at,
            label: format!("Adjust {}", param.name),
        });
        self.gesture = Some(ActiveGesture {
            at,
            start_value: start,
            raw_value: start,
            current_value: start,
            last_emitted: start,
            source: GestureSource::Pointer,
            last_dy: 0.0,
            in_detent: false,
            detent_accum_px: 0.0,
            default_norm: param.default.filter(|v| v.is_finite()).map(normalize_unit),
            step_count: param.discrete_steps(),
        });
    }

    /// Updates an active pointer drag with incremental `dy` travel.
    ///
    /// Moving up (`dy` decreasing) raises the value; moving down lowers it.
    /// Holding Ctrl scales sensitivity 10x without jumping when toggled mid-drag.
    /// Crossing the default value rests briefly unless Shift is held.
    pub fn pointer_move(
        &mut self,
        snapshot: Option<&EffectSnapshot>,
        param_id: u32,
        dy: f32,
        ctrl: bool,
        shift: bool,
    ) {
        self.reconcile(snapshot);
        if self.aborted_pointer_press {
            return;
        }
        let Some(g) = self.gesture.as_mut() else {
            return;
        };
        if !matches!(g.source, GestureSource::Pointer) || g.at.param != param_id {
            return;
        }
        if !dy.is_finite() {
            return;
        }
        let step_dy = (dy - g.last_dy) as f64;
        g.last_dy = dy;
        if step_dy == 0.0 {
            return;
        }

        let delta_up = -step_dy;
        let scale = if ctrl {
            COARSE_DRAG_PX * FINE_MULTIPLIER
        } else {
            COARSE_DRAG_PX
        };
        let delta_norm = delta_up / scale;

        if let Some(default_val) = g.default_norm {
            if g.in_detent {
                if shift {
                    g.in_detent = false;
                    g.detent_accum_px = 0.0;
                    g.raw_value = (g.raw_value + delta_norm).clamp(0.0, 1.0);
                } else {
                    g.detent_accum_px += delta_up;
                    if g.detent_accum_px.abs() < DETENT_ESCAPE_PX {
                        g.raw_value = default_val;
                    } else {
                        let excess_px =
                            g.detent_accum_px - g.detent_accum_px.signum() * DETENT_ESCAPE_PX;
                        g.in_detent = false;
                        g.detent_accum_px = 0.0;
                        g.raw_value = (default_val + excess_px / scale).clamp(0.0, 1.0);
                    }
                }
            } else {
                let prev = g.raw_value;
                let candidate = (prev + delta_norm).clamp(0.0, 1.0);
                let crossed = !shift
                    && ((prev < default_val && candidate >= default_val)
                        || (prev > default_val && candidate <= default_val));
                if crossed {
                    let px_to_default = (default_val - prev) * scale;
                    let rem_px = delta_up - px_to_default;
                    if rem_px.abs() < DETENT_ESCAPE_PX {
                        g.in_detent = true;
                        g.detent_accum_px = rem_px;
                        g.raw_value = default_val;
                    } else {
                        let excess_px = rem_px - rem_px.signum() * DETENT_ESCAPE_PX;
                        g.raw_value = (default_val + excess_px / scale).clamp(0.0, 1.0);
                    }
                } else {
                    g.raw_value = candidate;
                }
            }
        } else {
            g.raw_value = (g.raw_value + delta_norm).clamp(0.0, 1.0);
        }

        let next = quantize_value(g.raw_value, g.step_count);
        g.current_value = next;
        if next.is_finite() && (next - g.last_emitted).abs() > VALUE_EPSILON {
            g.last_emitted = next;
            let at = g.at;
            self.pending_intents.push(Intent::Set {
                at,
                normalized: next,
            });
        }
    }

    /// Finishes or cancels an active pointer drag on pointer release.
    pub fn pointer_up(
        &mut self,
        snapshot: Option<&EffectSnapshot>,
        param_id: u32,
        cancelled: bool,
    ) {
        self.reconcile(snapshot);
        if self.aborted_pointer_press {
            self.aborted_pointer_press = false;
            return;
        }
        let matches_active = self
            .gesture
            .as_ref()
            .is_some_and(|g| matches!(g.source, GestureSource::Pointer) && g.at.param == param_id);
        if !matches_active {
            return;
        }
        let g = self.gesture.take().expect("checked above");
        if cancelled {
            self.pending_intents.push(Intent::Cancel {
                at: g.at,
                restore: g.start_value,
            });
        } else {
            self.pending_intents.push(Intent::Commit { at: g.at });
        }
    }

    /// Toggles a two-step parameter between 0.0 and 1.0 in one undo step.
    pub fn toggle_param(&mut self, snapshot: Option<&EffectSnapshot>, param_id: u32) {
        self.reconcile(snapshot);
        if self.gesture.is_some() || self.type_entry.is_some() {
            return;
        }
        self.context_menu = None;
        let Some((snap, param)) = editable_param(snapshot, param_id) else {
            return;
        };
        if !param.is_toggle() {
            return;
        }
        let Some(current) = param.normalized.filter(|v| v.is_finite()) else {
            return;
        };
        let next = if current >= 0.5 { 0.0 } else { 1.0 };
        let at = snap.address(param_id);
        self.emit_one_shot(at, format!("Toggle {}", param.name), current, next);
    }

    /// Resets a parameter to its default value in one undo step (`Begin`, `Set`, `Commit`).
    pub fn reset_to_default(&mut self, snapshot: Option<&EffectSnapshot>, param_id: u32) {
        self.reconcile(snapshot);
        if self.gesture.is_some() || self.type_entry.is_some() {
            return;
        }
        let Some((snap, param)) = editable_param(snapshot, param_id) else {
            return;
        };
        let Some(default_raw) = param.default.filter(|v| v.is_finite()) else {
            return;
        };
        let Some(current) = param.normalized.filter(|v| v.is_finite()) else {
            return;
        };
        let target_val = param.quantize(default_raw);
        let at = snap.address(param_id);
        self.emit_one_shot(at, format!("Reset {}", param.name), current, target_val);
    }

    /// Steps a parameter from a keyboard press, keeping held repeats inside a
    /// single gesture until [`Self::key_step_up`] commits it.
    pub fn key_step_down(
        &mut self,
        snapshot: Option<&EffectSnapshot>,
        param_id: u32,
        key: StepKey,
        ctrl: bool,
    ) {
        self.reconcile(snapshot);
        if self.suppressed_keys.contains(&key)
            || self.context_menu.is_some()
            || self.type_entry.is_some()
        {
            return;
        }
        let Some((snap, param)) = editable_param(snapshot, param_id) else {
            return;
        };
        let at = snap.address(param_id);

        if let Some(existing) = &self.gesture {
            if !matches!(existing.source, GestureSource::Keyboard { .. }) || existing.at != at {
                return;
            }
        } else {
            let Some(raw_start) = param.normalized.filter(|v| v.is_finite()) else {
                return;
            };
            let start = param.quantize(raw_start);
            self.pending_intents.push(Intent::Begin {
                at,
                label: format!("Adjust {}", param.name),
            });
            self.gesture = Some(ActiveGesture {
                at,
                start_value: start,
                raw_value: start,
                current_value: start,
                last_emitted: start,
                source: GestureSource::Keyboard { key },
                last_dy: 0.0,
                in_detent: false,
                detent_accum_px: 0.0,
                default_norm: param.default.filter(|v| v.is_finite()).map(normalize_unit),
                step_count: param.discrete_steps(),
            });
        }

        let delta = if let Some(steps) = param.discrete_steps() {
            let max_idx = (steps - 1) as f64;
            let whole_steps = if key.is_page() {
                (max_idx * 0.1).round().max(1.0)
            } else {
                1.0
            };
            key.sign() * (whole_steps / max_idx)
        } else if key.is_page() {
            key.sign() * 0.10
        } else if ctrl {
            key.sign() * 0.001
        } else {
            key.sign() * 0.01
        };

        let g = self.gesture.as_mut().expect("gesture started above");
        g.source = GestureSource::Keyboard { key };
        g.raw_value = (g.raw_value + delta).clamp(0.0, 1.0);
        let next = quantize_value(g.raw_value, g.step_count);
        g.current_value = next;
        if next.is_finite() && (next - g.last_emitted).abs() > VALUE_EPSILON {
            g.last_emitted = next;
            self.pending_intents.push(Intent::Set {
                at,
                normalized: next,
            });
        }
    }

    /// Commits a held keyboard stepping gesture on key release.
    pub fn key_step_up(&mut self, snapshot: Option<&EffectSnapshot>, key: StepKey) -> bool {
        self.reconcile(snapshot);
        if self.suppressed_keys.contains(&key) {
            self.suppressed_keys.retain(|k| *k != key);
            return false;
        }
        let matches_held = self.gesture.as_ref().is_some_and(
            |g| matches!(g.source, GestureSource::Keyboard { key: held } if held == key),
        );
        if !matches_held {
            return false;
        }
        let g = self.gesture.take().expect("checked above");
        self.pending_intents.push(Intent::Commit { at: g.at });
        true
    }

    /// Commits a held keyboard gesture when focus leaves its control.
    pub fn commit_keyboard_gesture_if_for(
        &mut self,
        snapshot: Option<&EffectSnapshot>,
        param_id: u32,
    ) {
        self.reconcile(snapshot);
        let matches_param = self.gesture.as_ref().is_some_and(|g| {
            matches!(g.source, GestureSource::Keyboard { .. }) && g.at.param == param_id
        });
        if matches_param {
            let g = self.gesture.take().expect("checked above");
            self.pending_intents.push(Intent::Commit { at: g.at });
        }
        // The release may now go to another control, so do not wait for it.
        self.suppressed_keys.clear();
    }

    /// Cancels any active gesture (Escape), restoring its starting value.
    pub fn cancel_active_gesture(&mut self, snapshot: Option<&EffectSnapshot>) -> bool {
        let had_gesture = self.gesture.is_some();
        self.reconcile(snapshot);
        if let Some(g) = self.gesture.take() {
            self.suppress_held_input(g.source);
            self.pending_intents.push(Intent::Cancel {
                at: g.at,
                restore: g.start_value,
            });
            return true;
        }
        had_gesture
    }

    /// Opens the parameter context menu anchored at `anchor`.
    pub fn open_context_menu(
        &mut self,
        snapshot: Option<&EffectSnapshot>,
        param_id: u32,
        anchor: [f32; 2],
    ) -> bool {
        self.reconcile(snapshot);
        if self.gesture.is_some() || self.type_entry.is_some() {
            return false;
        }
        let Some(snap) = snapshot else {
            return false;
        };
        if snap.param(param_id).is_none() {
            return false;
        }
        self.context_menu = Some(ContextMenuState {
            at: snap.address(param_id),
            anchor,
            cursor: 0,
            return_focus: knob_key(param_id),
        });
        self.snap_menu_cursor_to_enabled(snapshot);
        true
    }

    pub fn close_context_menu(&mut self) -> Option<String> {
        self.context_menu.take().map(|m| m.return_focus)
    }

    /// Returns the five context menu items with honest enabled flags.
    pub fn context_menu_items(&self, snapshot: Option<&EffectSnapshot>) -> Vec<ContextMenuItem> {
        let Some(menu) = &self.context_menu else {
            return Vec::new();
        };
        let Some(snap) = snapshot else {
            return Vec::new();
        };
        if snap.target != menu.at.target
            || snap.instance != menu.at.instance
            || snap.generation != menu.at.generation
        {
            return Vec::new();
        }
        let Some(param) = snap.param(menu.at.param) else {
            return Vec::new();
        };
        let editable = self.gesture.is_none() && snap.status.is_live() && param.is_editable();
        let pinned = self.is_pinned(snap.instance, param.id);
        vec![
            ContextMenuItem {
                action: MenuAction::TypeInValue,
                key: "awk-ctx-type",
                label: "Type in value…",
                enabled: editable,
            },
            ContextMenuItem {
                action: MenuAction::ResetToDefault,
                key: "awk-ctx-reset",
                label: "Reset to default",
                enabled: editable && param.default.is_some_and(f64::is_finite),
            },
            ContextMenuItem {
                action: MenuAction::CopyValue,
                key: "awk-ctx-copy",
                label: "Copy value",
                enabled: param.normalized.is_some_and(f64::is_finite),
            },
            ContextMenuItem {
                action: MenuAction::PasteValue,
                key: "awk-ctx-paste",
                label: "Paste value",
                enabled: editable && self.copied_value.is_some(),
            },
            ContextMenuItem {
                action: MenuAction::TogglePin,
                key: "awk-ctx-pin",
                label: if pinned { "Unpin" } else { "Pin" },
                enabled: true,
            },
        ]
    }

    pub fn move_context_menu_cursor(&mut self, delta: isize, snapshot: Option<&EffectSnapshot>) {
        let items = self.context_menu_items(snapshot);
        let count = items.len();
        if count == 0 || delta == 0 {
            return;
        }
        let step = delta.signum();
        if let Some(menu) = self.context_menu.as_mut() {
            let start = menu.cursor.min(count - 1);
            for offset in 1..=count {
                let idx =
                    (start as isize + step * offset as isize).rem_euclid(count as isize) as usize;
                if items[idx].enabled {
                    menu.cursor = idx;
                    return;
                }
            }
        }
    }

    fn snap_menu_cursor_to_enabled(&mut self, snapshot: Option<&EffectSnapshot>) {
        let items = self.context_menu_items(snapshot);
        if let Some(menu) = self.context_menu.as_mut() {
            let cur_ok = items.get(menu.cursor).is_some_and(|item| item.enabled);
            if !cur_ok && let Some(first) = items.iter().position(|item| item.enabled) {
                menu.cursor = first;
            }
        }
    }

    /// Executes a context menu action. Returns `Some(focus_key)` when focus
    /// should move after the action (either to the type-in field or back to
    /// the parameter control).
    pub fn execute_menu_action(
        &mut self,
        snapshot: Option<&EffectSnapshot>,
        action: MenuAction,
    ) -> Option<String> {
        self.reconcile(snapshot);
        let items = self.context_menu_items(snapshot);
        if !items
            .iter()
            .any(|item| item.action == action && item.enabled)
        {
            return None;
        }
        let menu = self.context_menu.take()?;
        let snap = snapshot?;
        let param = snap.param(menu.at.param)?;

        match action {
            MenuAction::TypeInValue => {
                if self.open_type_entry(snapshot, menu.at.param) {
                    Some("awk-type-input".to_owned())
                } else {
                    Some(menu.return_focus)
                }
            }
            MenuAction::ResetToDefault => {
                self.reset_to_default(snapshot, menu.at.param);
                Some(menu.return_focus)
            }
            MenuAction::CopyValue => {
                if let Some(v) = param.normalized.filter(|v| v.is_finite()) {
                    self.copied_value = Some(normalize_unit(v));
                }
                Some(menu.return_focus)
            }
            MenuAction::PasteValue => {
                if self.gesture.is_none()
                    && is_addr_editable(menu.at, snapshot)
                    && let Some(copied) = self.copied_value
                    && let Some(current) = param.normalized.filter(|v| v.is_finite())
                {
                    let target_val = param.quantize(copied);
                    self.emit_one_shot(
                        menu.at,
                        format!("Paste {}", param.name),
                        current,
                        target_val,
                    );
                }
                Some(menu.return_focus)
            }
            MenuAction::TogglePin => {
                self.toggle_pin(menu.at.instance, menu.at.param);
                Some(menu.return_focus)
            }
        }
    }

    /// Activates the currently highlighted context menu item.
    pub fn activate_context_menu_cursor(
        &mut self,
        snapshot: Option<&EffectSnapshot>,
    ) -> Option<String> {
        let items = self.context_menu_items(snapshot);
        let cursor = self.context_menu.as_ref()?.cursor;
        let item = items.get(cursor)?;
        if !item.enabled {
            return None;
        }
        self.execute_menu_action(snapshot, item.action)
    }

    /// Opens the "Type in value" dialog for an editable parameter on a live effect.
    pub fn open_type_entry(&mut self, snapshot: Option<&EffectSnapshot>, param_id: u32) -> bool {
        self.reconcile(snapshot);
        if self.gesture.is_some() || self.type_entry.is_some() {
            return false;
        }
        self.context_menu = None;
        let Some((snap, param)) = editable_param(snapshot, param_id) else {
            return false;
        };
        let current_hint = match param.normalized.filter(|v| v.is_finite()) {
            Some(v) => format!(
                "Current: {:.1}% (enter e.g. 50% or 0.5)",
                normalize_unit(v) * 100.0
            ),
            None => "Enter e.g. 50% or 0.5".to_owned(),
        };
        self.entry_edit.replace_text("");
        self.type_entry = Some(TypeEntryState {
            at: snap.address(param_id),
            param_name: param.name.clone(),
            current_hint,
            return_focus: knob_key(param_id),
            error: None,
        });
        true
    }

    /// Validates and commits the typed value. On refusal, keeps the dialog open
    /// with a clear error message and emits no intent.
    pub fn submit_type_entry(&mut self, snapshot: Option<&EffectSnapshot>) -> Option<String> {
        self.reconcile(snapshot);
        let entry = self.type_entry.clone()?;
        if self.gesture.is_some() {
            self.type_entry = None;
            return Some(entry.return_focus);
        }
        let Some((snap, param)) = editable_param(snapshot, entry.at.param) else {
            self.type_entry = None;
            return Some(entry.return_focus);
        };
        if snap.address(param.id) != entry.at {
            self.type_entry = None;
            return Some(entry.return_focus);
        }

        let raw_text = self.entry_edit.text.clone();
        match parse_typed_value(&raw_text) {
            Ok(parsed) => {
                let target_val = param.quantize(parsed);
                let current = param.normalized.unwrap_or(0.0);
                self.type_entry = None;
                self.emit_one_shot(entry.at, format!("Set {}", param.name), current, target_val);
                Some(entry.return_focus)
            }
            Err(message) => {
                if let Some(active) = self.type_entry.as_mut() {
                    active.error = Some(message);
                }
                None
            }
        }
    }

    pub fn cancel_type_entry(&mut self) -> Option<String> {
        self.type_entry.take().map(|e| e.return_focus)
    }

    /// Requests toggling the plugin's own native window when supported and not offline.
    pub fn request_toggle_editor(&mut self, snapshot: Option<&EffectSnapshot>) {
        self.reconcile(snapshot);
        let Some(snap) = snapshot else {
            return;
        };
        if snap.status.is_offline() {
            return;
        }
        let Some(open) = snap.editor else {
            return;
        };
        self.pending_intents.push(Intent::OpenEditor {
            target: snap.target,
            instance: snap.instance,
            generation: snap.generation,
            open: !open,
        });
    }

    /// Builds the hint line text for the header: active gesture takes priority,
    /// then hovered control, then focused control.
    pub fn hint_line(
        &self,
        snap: Option<&EffectSnapshot>,
        labels: &HashMap<u32, ParamLabel>,
    ) -> String {
        let Some(snap) = snap else {
            return "Select a plugin effect to adjust its parameters.".to_owned();
        };
        if let EffectStatus::Offline(reason) = &snap.status {
            return format!("Offline: {reason}");
        }
        let active_id = self
            .gesture
            .as_ref()
            .filter(|g| {
                g.at.target == snap.target
                    && g.at.instance == snap.instance
                    && g.at.generation == snap.generation
            })
            .map(|g| g.at.param);
        let candidate = active_id.or(self.hovered_param).or(self.focused_param);
        if let Some(pid) = candidate
            && let Some(param) = snap.param(pid)
        {
            let name = labels
                .get(&pid)
                .map_or(param.name.as_str(), |l| l.screen.as_str());
            let value = self.displayed_value_text(snap, param);
            if param.read_only {
                return format!("{name}: {value} (read-only)");
            }
            return format!("{name}: {value}");
        }
        "Drag up/down · Ctrl fine · Shift no detent · Alt/Mid-click reset · Right-click menu"
            .to_owned()
    }

    fn emit_one_shot(&mut self, at: Address, label: String, current: f64, next: f64) {
        if self.gesture.is_some() || !next.is_finite() {
            return;
        }
        let clamped = normalize_unit(next);
        let cur = normalize_unit(current);
        if (clamped - cur).abs() <= VALUE_EPSILON {
            return;
        }
        self.pending_intents.push(Intent::Begin { at, label });
        self.pending_intents.push(Intent::Set {
            at,
            normalized: clamped,
        });
        self.pending_intents.push(Intent::Commit { at });
    }
}

fn normalize_unit(value: f64) -> f64 {
    let clamped = value.clamp(0.0, 1.0);
    if clamped == 0.0 { 0.0 } else { clamped }
}

fn fnv_write(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn compute_rows_structure_hash(rows: &[DisplayRow]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv_write(&mut h, &(rows.len() as u64).to_le_bytes());
    for row in rows {
        fnv_write(&mut h, &row.height().to_bits().to_le_bytes());
        match row {
            DisplayRow::SectionHeader { key, title, count } => {
                fnv_write(&mut h, &[0]);
                fnv_write(&mut h, &(key.len() as u64).to_le_bytes());
                fnv_write(&mut h, key.as_bytes());
                fnv_write(&mut h, &(title.len() as u64).to_le_bytes());
                fnv_write(&mut h, title.as_bytes());
                fnv_write(&mut h, &(*count as u64).to_le_bytes());
            }
            DisplayRow::KnobRow { key, param_ids } => {
                fnv_write(&mut h, &[1]);
                fnv_write(&mut h, &(key.len() as u64).to_le_bytes());
                fnv_write(&mut h, key.as_bytes());
                fnv_write(&mut h, &(param_ids.len() as u64).to_le_bytes());
                for &pid in param_ids {
                    fnv_write(&mut h, &pid.to_le_bytes());
                }
            }
        }
    }
    h
}

fn quantize_value(value: f64, step_count: Option<u32>) -> f64 {
    let clamped = if value.is_finite() {
        normalize_unit(value)
    } else {
        0.0
    };
    if let Some(steps) = step_count.filter(|&n| n >= 2) {
        let max_idx = (steps - 1) as f64;
        normalize_unit((clamped * max_idx).round() / max_idx)
    } else {
        clamped
    }
}

fn is_addr_present(at: Address, snapshot: Option<&EffectSnapshot>) -> bool {
    let Some(snap) = snapshot else {
        return false;
    };
    snap.target == at.target
        && snap.instance == at.instance
        && snap.generation == at.generation
        && snap.param(at.param).is_some()
}

fn is_addr_editable(at: Address, snapshot: Option<&EffectSnapshot>) -> bool {
    let Some(snap) = snapshot else {
        return false;
    };
    if !snap.status.is_live() {
        return false;
    }
    if snap.target != at.target || snap.instance != at.instance || snap.generation != at.generation
    {
        return false;
    }
    snap.param(at.param).is_some_and(ParamSnapshot::is_editable)
}

fn editable_param(
    snapshot: Option<&EffectSnapshot>,
    param_id: u32,
) -> Option<(&EffectSnapshot, &ParamSnapshot)> {
    let snap = snapshot?;
    if !snap.status.is_live() {
        return None;
    }
    let param = snap.param(param_id)?;
    param.is_editable().then_some((snap, param))
}
