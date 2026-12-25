//! Isolated preview harness for the Manifold instrument interface module
//! (MAN-UI-01). Development fixture only: no audio, no engine, no project
//! document. The harness plays the host role for the fixture instance —
//! applying emitted intents to the in-memory instance record — and records
//! every intent in a visible log so reviewers can watch exactly what the
//! panel emits. Compiled standalone: the module never enters the Studio
//! binary until Astra registers it.
#![forbid(unsafe_code)]

// The module is library-shaped: the harness exercises the interactive
// surface, while host-integration items (state writing, health transitions,
// some descriptor metadata) only gain callers when Astra composes the module.
#[allow(dead_code)]
#[path = "../studio/manifold/mod.rs"]
mod manifold;

use manifold::{Action, BrowserEntry, ClipIdentity, DeviceFamily, EntryOrigin, Host, Intent, PeakTruth, State, addflow, browser, dispatch, panel, replace};
use rizzdaw_rune::design::{CAPTION, Direction, LABEL, Tokens};
use rune::tok::space::{S2, S3, S6};
use rune::{Cx, El, col, row, text};

pub struct Preview {
    manifold: State,
    /// Every emitted intent, newest last — visible proof of the typed
    /// instance+key contract.
    log: Vec<String>,
    /// Emitted batches as received — one entry per musician gesture.
    batches: Vec<Vec<Intent>>,
    direction: Direction,
    grids: std::collections::HashMap<&'static str, manifold::grid::RangeGrid>,
    grid_log: Vec<manifold::grid::Batch>,
}

impl Default for Preview {
    fn default() -> Self {
        let mut manifold = State::fixture();
        // The fixture opens its editor immediately: one Plucked String
        // instance at contract defaults.
        let _ = manifold::reduce(&mut manifold, Action::OpenEditor(manifold::InstanceId(1)));
        // Generated development-fixture waveform: visibly labeled as such in
        // the panel, data-only, never audio.
        let _ = manifold::reduce(
            &mut manifold,
            Action::SupplyWaveform {
                instance: manifold::InstanceId(1),
                sample_count: 48000,
                peaks: manifold::state::generated_fixture_peaks(96, 48000),
            },
        );
        // U22 fixture catalog: entries across all three families, factory
        // and user records alike, visibly development content. Supplied
        // through the same reducer path a host uses.
        let entry = |key: &str, name: &str, family: DeviceFamily, origin: EntryOrigin, favorite: bool| {
            BrowserEntry {
                key: key.to_owned(),
                name: name.to_owned(),
                family,
                origin,
                favorite,
            }
        };
        let _ = manifold::reduce(
            &mut manifold,
            Action::SupplyBrowserCatalog {
                entries: vec![
                    entry("rizzdaw/forge", "Forge", DeviceFamily::Forge, EntryOrigin::Factory, false),
                    entry("forge-preset-night-keys", "Night keys", DeviceFamily::Forge, EntryOrigin::Factory, true),
                    entry("forge-user-kyle-lead", "Kyle's lead", DeviceFamily::Forge, EntryOrigin::User, false),
                    entry("manifold/plucked-string", "Plucked String", DeviceFamily::Strings, EntryOrigin::Factory, false),
                    entry("strings-glass-bow", "Glass Bow", DeviceFamily::Strings, EntryOrigin::Factory, true),
                    entry("strings-user-cello-fx", "Cello FX", DeviceFamily::Strings, EntryOrigin::User, false),
                    entry("granular-clouds", "Clouds", DeviceFamily::Granular, EntryOrigin::Factory, false),
                    entry("granular-user-vox-shimmer", "Vox shimmer", DeviceFamily::Granular, EntryOrigin::User, true),
                ],
            },
        );
        // U11 fixture grids: decay/brightness ranges from the descriptor
        // contract, seeded visibly as generated fixture content.
        let mut grids = std::collections::HashMap::new();
        let mut decay = manifold::grid::RangeGrid::new("decay", 7680, 0.1, 10.0);
        decay.insert(480, 2.5).ok();
        decay.insert(1920, 4.0).ok();
        decay.selected = None;
        let mut brightness = manifold::grid::RangeGrid::new("brightness", 7680, 0.0, 1.0);
        brightness.insert(960, 0.72).ok();
        brightness.selected = None;
        grids.insert("decay", decay);
        grids.insert("brightness", brightness);
        Self {
            manifold,
            log: Vec::new(),
            batches: Vec::new(),
            direction: Direction::Instrument,
            grids,
            grid_log: Vec::new(),
        }
    }
}

impl manifold::grid::GridHost for Preview {
    fn grid(&self, param: &str) -> Option<&manifold::grid::RangeGrid> {
        self.grids.get(param)
    }
    fn grid_mut(&mut self, param: &str) -> Option<&mut manifold::grid::RangeGrid> {
        self.grids.get_mut(param)
    }
    fn record_batch(&mut self, batch: manifold::grid::Batch) {
        self.grid_log.push(batch);
    }
}

impl Host for Preview {
    fn manifold(&self) -> &State {
        &self.manifold
    }
    fn manifold_mut(&mut self) -> &mut State {
        &mut self.manifold
    }
    fn emit(&mut self, intent: Intent) {
        self.log.push(format!("{intent:?}"));
    }
    fn emit_batch(&mut self, intents: Vec<Intent>) {
        self.batches.push(intents.clone());
        for intent in intents {
            self.emit(intent);
        }
    }
}

fn view(s: &Preview, cx: &mut Cx<Preview>) -> El {
    let t = s.direction.tokens();
    let width = cx.window_size().0;
    let compact = width < 900.0;
    let mut root = col()
        .key("manifold-preview")
        .fill(t.background)
        .padding(S6)
        .gap(S3);
    root = root.child(
        row().center_y().gap(S2).child(
            text("Manifold interface preview — development fixture")
                .font(LABEL)
                .color(t.secondary),
        ),
    );
    root = root.child(
        row().center_y().gap(S2).child(
            open_add_button(t),
        )
        .child(open_browser_button(t))
        .child(link_clip_button(t))
        .child(open_granular_button(t)),
    );
    // U08: the panel is composed with flexible height inside the bounded
    // window, exactly as the host wrapper must bind it — its internal scroll
    // viewport activates whenever content exceeds the available body.
    root = root.child(panel::view(s, cx, t, compact).grow(1.0));
    root = root.child(addflow::view(s, cx, t));
    root = root.child(browser::view(s, cx, t));
    root = root.child(replace::view(s, cx, t));
    root = root.child(manifold::grid::grid_view(s, cx, t, "decay"));
    root = root.child(manifold::grid::grid_view(s, cx, t, "brightness"));
    if !s.log.is_empty() {
        let mut log = col().gap(S2 / 2.0).child(
            text("Emitted intents")
                .font(CAPTION)
                .color(t.secondary),
        );
        for line in s.log.iter().rev().take(8).rev() {
            log = log.child(text(line.clone()).font(CAPTION).color(t.accent));
        }
        root = root.child(log);
    }
    root
}

fn open_add_button(t: Tokens) -> El {
    let face = row()
        .key("manifold-open-addflow")
        .role("button")
        .label("Add instrument")
        .center()
        .h(28.0)
        .px(S3)
        .radius(5.0)
        .border(1.0, t.stroke)
        .fill(t.raised)
        .child(text("Add instrument").font(LABEL).color(t.text));
    t.interactive(face)
        .press_on_return()
        .on_press(|s: &mut Preview| dispatch(s, Action::OpenAddFlow))
}

fn open_browser_button(t: Tokens) -> El {
    let face = row()
        .key("manifold-open-browser")
        .role("button")
        .label("Open instrument browser")
        .center()
        .h(28.0)
        .px(S3)
        .radius(5.0)
        .border(1.0, t.stroke)
        .fill(t.raised)
        .child(text("Open browser").font(LABEL).color(t.text));
    t.interactive(face)
        .press_on_return()
        .on_press(|s: &mut Preview| dispatch(s, Action::OpenBrowser))
}

/// U23 harness control: binds the fixture clip and supplies verified truth
/// U24: open the granular development-fixture editor the way a host would
/// supply it — the Clouds instance appears and its editor opens, with the
/// partial support truth of the connected fixture device certified through
/// the same reducer path: five primaries supported, grain envelope and gate
/// release explicitly unsupported.
fn open_granular_button(t: Tokens) -> El {
    let face = row()
        .key("manifold-open-granular")
        .role("button")
        .label("Open granular fixture")
        .center()
        .h(28.0)
        .px(S3)
        .radius(5.0)
        .border(1.0, t.stroke)
        .fill(t.raised)
        .child(text("Open granular").font(LABEL).color(t.text));
    t.interactive(face)
        .press_on_return()
        .on_press(|s: &mut Preview| {
            let id = manifold::InstanceId(2);
            if !s.manifold.instances.iter().any(|i| i.id == id) {
                s.manifold
                    .instances
                    .push(manifold::Instance::fixture_granular(id, "Clouds"));
            }
            dispatch(s, Action::OpenEditor(id));
            dispatch(s, Action::SupplyControlSupport {
                instance: id,
                supported: vec![
                    "grainSize".to_owned(),
                    "density".to_owned(),
                    "position".to_owned(),
                    "pitch".to_owned(),
                    "spray".to_owned(),
                ],
            });
            // U25: the fixture chain through the same host supply path.
            dispatch(s, Action::SupplyInsertChain {
                instance: id,
                chain: manifold::insert::fixture_chain(),
            });
        })
}

/// in the documented host order — clip identity first, waveform re-supply
/// to bind the generation, then grain positions and peak certification.
fn link_clip_button(t: Tokens) -> El {
    let face = row()
        .key("manifold-link-clip")
        .role("button")
        .label("Link fixture clip")
        .center()
        .h(28.0)
        .px(S3)
        .radius(5.0)
        .border(1.0, t.stroke)
        .fill(t.raised)
        .child(text("Link clip").font(LABEL).color(t.text));
    t.interactive(face)
        .press_on_return()
        .on_press(|s: &mut Preview| {
            let id = manifold::InstanceId(1);
            dispatch(s, Action::SupplyClipIdentity {
                instance: id,
                clip: Some(ClipIdentity {
                    name: "Fixture clip".to_owned(),
                    generation: 1,
                }),
            });
            dispatch(s, Action::SupplyWaveform {
                instance: id,
                sample_count: 48000,
                peaks: manifold::state::generated_fixture_peaks(96, 48000),
            });
            dispatch(s, Action::SupplyGrainPositions {
                instance: id,
                positions: vec![(1200, 400), (3600, 400), (8000, 800), (16000, 900)],
                computed_for: (0, 48000),
                stamp: 1,
            });
            dispatch(s, Action::SupplyPeakTruth {
                instance: id,
                truth: PeakTruth::Verified,
            });
        })
}

fn main() {
    rune::run(rune::AppSpec::new(
        "RizzDAW / Manifold interface preview",
        (1920.0, 1080.0),
        Preview::default,
        view,
    ));
}

#[cfg(test)]
#[path = "../studio/manifold/harness_tests.rs"]
mod harness_tests;
