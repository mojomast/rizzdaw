//! Devices inspector EQ. Dragging previews a static target; only release
//! changes the document. The workspace panel has its own pin and worker.
use super::eq_plot::{Handle, Plot};
#[cfg(not(feature = "workspace-experimental"))]
use super::eq_response;
use super::{PedalColors, Rack, Studio};
#[cfg(feature = "workspace-experimental")]
use crate::eq_response;
use rizz_core::edit::DeviceTarget;
use rizz_core::{DeviceId, DeviceSlot, ProjectId};
use rizz_dsp::{FilterMode, equalizer};
use rizzdaw_rune::design::CAPTION;
use rune::{El, Phase, col, text};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq)]
struct Owner {
    session: ProjectId,
    target: DeviceTarget,
    device: DeviceId,
    revision: u64,
    rate: u32,
}

impl Owner {
    fn current(self, s: &Studio) -> bool {
        if self.session != s.session_id
            || self.revision != s.song.ctl.document_revision()
            || self.rate != s.song.ctl.render_rate()
        {
            return false;
        }
        let doc = s.song.doc();
        let slots = match doc.tracks().get(s.track).filter(|_| !s.fx.master) {
            Some(t) if self.target == DeviceTarget::Track(t.id()) => t.devices(),
            None if self.target == DeviceTarget::Master => doc.master().devices(),
            _ => return false,
        };
        slots
            .iter()
            .find(|d| Some(d.id()) == s.fx.device)
            .or_else(|| slots.first())
            .is_some_and(|d| d.id() == self.device)
    }
}

struct Drag {
    owner: Owner,
    index: usize,
    start: Handle,
    preview: Handle,
    shift: bool,
}

impl Drag {
    fn commit(self, s: &mut Studio) {
        let Owner { target, device, .. } = self.owner;
        let i = self.index;
        let a = self.start;
        let b = self.preview;
        let values = [
            (a.hz != b.hz).then_some(b.hz),
            (a.db != b.db).then_some(b.db),
            (a.q != b.q).then_some(b.q),
        ];
        if values.iter().all(Option::is_none) {
            return;
        }
        if crate::forge::pending(s) {
            s.notice = "Apply or cancel the Forge draft before editing EQ".into();
            return;
        }
        s.run(|ctl| {
            anyhow::ensure!(
                ctl.document_revision() == self.owner.revision && !ctl.undo_stack().in_gesture(),
                "Equalizer changed during drag"
            );
            #[cfg(feature = "workspace-experimental")]
            if let DeviceTarget::Track(track) = target {
                return ctl.set_eq_band(track, device, self.owner.revision, i, values);
            }
            // The track-only batch command isn't available for master inserts
            // or in the base build. At most two axes change. If the second
            // scalar fails, restore the first including its absent-key state.
            let before = ctl.project().clone();
            ctl.begin_gesture("Adjust Equalizer band");
            let mut first = None;
            let mut result = Ok(());
            for (desc, value) in equalizer::ROWS[i][2..5].iter().zip(values) {
                let Some(value) = value else { continue };
                if let Err(error) = ctl.set_builtin_param(target, device, desc.key, value) {
                    result = match first {
                        Some(key) => ctl
                            .cancel_builtin_drag(&before, device, key)
                            .and(Err(error)),
                        None => Err(error),
                    };
                    break;
                }
                first = Some(desc.key);
            }
            ctl.end_gesture();
            result
        });
    }
}

#[derive(PartialEq)]
struct Settings {
    bands: [equalizer::Band; equalizer::BANDS],
    enabled: bool,
    rate: u32,
}

struct CachedCurve {
    settings: Settings,
    points: Vec<(f32, f32)>,
}

#[derive(Default)]
pub(super) struct State {
    drag: Option<Drag>,
    cache: RefCell<Option<CachedCurve>>,
}

pub(super) fn graph(
    rack: &Rack<'_>,
    s: &Studio,
    slot: &DeviceSlot,
    colors: PedalColors,
    (width, height): (f32, f32),
) -> El {
    let rate = s.song.ctl.render_rate();
    let owner = Owner {
        session: s.session_id,
        device: slot.id(),
        target: rack.target,
        revision: s.song.ctl.document_revision(),
        rate,
    };
    if rate <= 40
        || equalizer::params()
            .iter()
            .any(|d| rack.param_unknown(s, slot.id(), d.key))
    {
        return text("EQ response unavailable")
            .font(CAPTION)
            .color(colors.ink);
    }
    let state = &s.fx.eq;
    let selected = s.fx.band.min(equalizer::BANDS - 1);
    let drag = state
        .drag
        .as_ref()
        .filter(|d| d.owner == owner && d.index == selected);
    let mut bands = equalizer::bands(|_, d| slot.params().get(d.key));
    let solo = bands.iter().any(|b| b.enabled && b.solo);
    let locked = rack.locked
        || matches!(rack.target, DeviceTarget::Track(id) if s.song.ctl.track_locked(id).unwrap_or(true));
    let handles = bands.map(|b| {
        let gain = matches!(
            b.mode,
            FilterMode::Peak | FilterMode::LowShelf | FilterMode::HighShelf
        ) && !solo
            && b.enabled;
        Handle {
            hz: b.hz.min(rate as f32 * 0.5),
            db: if gain { b.db } else { 0. },
            q: b.q,
            gain,
            editable: !locked && slot.enabled() && b.enabled && !solo,
        }
    });
    let mut shown = handles;
    if let Some(d) = drag {
        shown[selected] = d.preview;
        let b = &mut bands[selected];
        b.hz = d.preview.hz;
        if d.preview.gain {
            b.db = d.preview.db;
        }
        b.q = d.preview.q;
    }
    let settings = Settings {
        bands,
        enabled: slot.enabled(),
        rate,
    };
    let mut cache = state.cache.borrow_mut();
    if cache.as_ref().is_none_or(|old| old.settings != settings) {
        let Some(points) = eq_response::sample(&bands, slot.enabled(), rate) else {
            return text("EQ response unavailable")
                .font(CAPTION)
                .color(colors.ink);
        };
        *cache = Some(CachedCurve { settings, points });
    }
    let curve = &cache.as_ref().unwrap().points;
    let reserve = if rack.compact { 132. } else { 206. };
    let plot = Plot::new(
        width.min(980.) - 4.,
        (height - reserve).clamp(105., 300.),
        rate as f32,
    );
    let graph = plot
        .draw(
            "fx-eq-graph",
            curve,
            &shown,
            Some(selected),
            colors.ink,
            colors.accent,
        )
        .label("Equalizer static response")
        .help("Drag a numbered band for frequency and gain. Shift-drag for frequency and Q.")
        .on_drag(move |s: &mut Studio, d, tx| {
            if !owner.current(s) || d.cancelled() {
                s.fx.eq.drag = None;
                tx.instant();
                return;
            }
            match d.phase {
                Phase::Down => {
                    s.fx.eq.drag = None;
                    let Some(i) = plot.hit(&handles, Some(selected), d.x, d.y) else {
                        return;
                    };
                    s.fx.band = i;
                    let start = handles[i];
                    if start.editable {
                        d.set_data_xy([d.x, d.y]);
                        s.fx.eq.drag = Some(Drag {
                            owner,
                            index: i,
                            start,
                            preview: start,
                            shift: d.press_mods().shift,
                        });
                    }
                }
                Phase::Move => {
                    if let Some(g) = &mut s.fx.eq.drag
                        && g.owner == owner
                        && g.index == s.fx.band
                    {
                        let [x, y] = d.data_xy();
                        g.preview = plot.moved(g.start, d.x - x, d.y - y, g.shift);
                        g.preview.q = equalizer::ROWS[g.index][4].clamp(g.preview.q);
                    }
                }
                Phase::Up => {
                    if let Some(g) = s.fx.eq.drag.take()
                        && g.owner == owner
                        && g.index == s.fx.band
                    {
                        g.commit(s);
                    }
                }
            }
            tx.instant();
        });
    let b = shown[selected];
    let hint = if !slot.enabled() {
        "Bypassed"
    } else if solo {
        "Solo audition"
    } else if !b.editable {
        "Read only"
    } else if drag.is_some() {
        "Preview"
    } else {
        "Static · Shift-drag Q"
    };
    let gain = if b.gain {
        format!("{:+.1} dB", b.db)
    } else {
        "—".into()
    };
    let summary = format!(
        "B{}   {:.1} Hz   {gain}   Q{:.2}   ·   {hint}",
        selected + 1,
        b.hz,
        b.q
    );
    col().items_center().child(graph).child(
        text(summary)
            .key("fx-eq-readout")
            .font(CAPTION)
            .color(colors.ink),
    )
}
