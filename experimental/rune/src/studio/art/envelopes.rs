//! Read-only timeline projection. Only the sidebar labels are controls; the
//! entire strip over a clip (including its edges) belongs to the clip.
use super::{ArrangementDropMetrics, Palette, Studio, hover_enter, hover_exit, lift, short, tint};
use rizz_core::{DeviceKind, Track, params::ParamDesc};
use rizz_engine::{
    automation::{self, Parameter, Point, Shape},
    mix::{MusicRack, v2::Patch},
    rack::macro_lanes,
};
use rizzdaw_rune::controller::routing::MixAutomationLane;
use rune::{El, canvas, el};

#[derive(Clone, Copy)]
enum Source {
    Fx(rizz_core::DeviceId, &'static ParamDesc),
    Macro(usize),
    Mix(MixAutomationLane),
}

struct Lane {
    title: String,
    source: Source,
    points: Vec<Point>,
}

fn lanes(track: &Track) -> Vec<Lane> {
    let mut out = Vec::new();
    let Some(json) = track.passthrough().as_json() else {
        return out;
    };
    // Avoid decoding unrelated track metadata once per reader on every pan.
    // Use the engine readers for validation, including point and lane limits.
    if json.contains("org.rizzdaw.effect-lanes")
        && let Ok(bank) = automation::Lanes::read(track)
    {
        for lane in bank.lanes {
            let Parameter::Builtin { kind, key } = lane.parameter else {
                continue;
            };
            // A track can also be the storage carrier for master envelopes.
            let Some(slot) = track
                .devices()
                .iter()
                .position(|d| d.id() == lane.device && d.kind() == &DeviceKind::Builtin(kind))
            else {
                continue;
            };
            let Some((_, desc)) =
                rizz_core::params::find_param(rizz_dsp::builtin_params(kind), &key)
            else {
                continue;
            };
            out.push(Lane {
                title: format!("FX {:02} · {}", slot + 1, desc.name),
                source: Source::Fx(lane.device, desc),
                points: lane.points,
            });
        }
    }
    if json.contains(macro_lanes::KEY)
        && let Ok(bank) = macro_lanes::Lanes::read(track)
        && !bank.lanes.is_empty()
        && let Ok(Some(rack)) = MusicRack::read(track)
    {
        // Give both editors a place in a two-strip row, even with many FX.
        let fx_count = out.len();
        for lane in bank.lanes {
            let Ok(index) = macro_lanes::index(&lane.target) else {
                continue;
            };
            let name = rack.labels[index].trim();
            out.push(Lane {
                title: format!(
                    "M{} · {}",
                    index + 1,
                    if name.is_empty() { "Macro" } else { name }
                ),
                source: Source::Macro(index + 1),
                points: lane.points,
            });
        }
        if fx_count > 1 && out.len() > fx_count {
            out[1..=fx_count].rotate_right(1);
        }
    }
    // Normalize mix points before interpolation: cutoff ramps in octaves,
    // unlike the Filter insert's interpolation in Hz.
    if json.contains("org.rizzdaw.mix")
        && let Ok(patch) = Patch::read(track)
    {
        for (title, points, kind) in [
            (
                "Mix · Volume offset",
                patch.volume,
                MixAutomationLane::Volume,
            ),
            ("Mix · Pan offset", patch.pan, MixAutomationLane::Pan),
            ("Mix · Cutoff", patch.cutoff, MixAutomationLane::Filter),
        ] {
            if !points.is_empty() {
                out.push(Lane {
                    title: title.into(),
                    source: Source::Mix(kind),
                    points: points
                        .into_iter()
                        .map(|pt| Point {
                            tick: pt.tick,
                            value: kind.normalize(pt.value).into(),
                            shape: Shape::Linear,
                        })
                        .collect(),
                });
            }
        }
    }
    out
}

// Regular samples capture curved segments and log axes. Merge in real knots
// so sparse peaks and step edges don't get shifted to a sampling boundary.
const SAMPLES: usize = 128;
const KNOTS: usize = 96;

impl Lane {
    fn trace(
        &self,
        m: ArrangementDropMetrics,
        top: f32,
        height: f32,
        pad: f32,
    ) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
        let y = |value: f64| {
            let norm = match self.source {
                Source::Fx(_, desc) => desc.normalize(value as f32),
                _ => value as f32,
            };
            top + pad + (1. - norm.clamp(0., 1.)) * (height - 2. * pad)
        };
        let left = f64::from(m.left);
        let span = f64::from(m.width) / f64::from(m.ppt);
        let x = |tick: i64| ((tick as f64 - left) * f64::from(m.ppt)) as f32;
        let points = &self.points;
        let from = points.partition_point(|p| x(p.tick) < 0.);
        let to = points.partition_point(|p| x(p.tick) <= m.width);
        let visible = &points[from..to];
        let mut ticks = Vec::with_capacity(KNOTS + SAMPLES + 1);
        let mut markers = Vec::new();
        crate::automation::projection::strip_ticks(visible, &mut ticks, KNOTS);
        if visible.len() <= 24 {
            markers.extend(visible.iter().map(|p| [x(p.tick), y(p.value)]));
        }
        let samples = if points.len() == 1 { 1 } else { SAMPLES };
        ticks.extend(
            (0..=samples).map(|i| (left + span * i as f64 / samples as f64).floor() as i64),
        );
        ticks.sort_unstable();
        ticks.dedup();
        let mut path = Vec::with_capacity(ticks.len() + 2);
        for tick in ticks {
            let px = x(tick).clamp(0., m.width);
            let i = points.partition_point(|p| p.tick < tick);
            if i > 0
                && points.get(i).is_some_and(|p| p.tick == tick)
                && points[i - 1].shape == Shape::Step
                && px > 0.
            {
                path.push([px, y(points[i - 1].value)]);
            }
            if let Some(value) = automation::evaluate(points, tick) {
                path.push([px, y(value)]);
            }
        }
        if let Some(&[px, py]) = path.last()
            && px < m.width
        {
            path.push([m.width, py]);
        }
        (path, markers)
    }
}

pub(super) struct Strips {
    metrics: ArrangementDropMetrics,
    visible: Vec<Lane>,
    hidden: usize,
    pitch: f32,
    label_pitch: f32,
}

impl Strips {
    pub(super) fn new(track: &Track, metrics: ArrangementDropMetrics, u: f32) -> Self {
        let mut visible = if metrics.width >= 32. * u {
            lanes(track)
        } else {
            Vec::new()
        };
        let row = metrics.row_height / u;
        let limit = if row >= 99. {
            3
        } else if row >= 70. {
            2
        } else {
            1
        };
        let hidden = visible.len().saturating_sub(limit);
        visible.truncate(limit);
        Self {
            metrics,
            visible,
            hidden,
            pitch: (row - 29.).clamp(9., 15.) * u,
            label_pitch: 16. * u,
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.pitch * self.visible.len() as f32
    }

    pub(super) fn label_height(&self) -> f32 {
        self.label_pitch * self.visible.len() as f32
    }

    pub(super) fn draw(self, mut body: El, p: &Palette, track: &Track, y: f32) -> El {
        if self.visible.is_empty() {
            return body;
        }
        let m = self.metrics;
        let u = p.scale;
        let bottom = y + m.row_height;
        let id = track.id();
        let n = self.visible.len();
        let height = self.height();
        let mut art = rune::Shape::new();
        for (i, lane) in self.visible.iter().enumerate() {
            let color = match lane.source {
                Source::Fx(..) => lift(tint(track), 0.42),
                Source::Macro(_) => lift(p.accent, 0.42),
                Source::Mix(_) => p.ink,
            };
            let top = i as f32 * self.pitch;
            let (path, markers) = lane.trace(m, top, self.pitch, 2. * u);
            art = art
                .rect([0., top, m.width, self.pitch], p.bg.alpha(0.88))
                .rect([0., top, m.width, u], color.alpha(0.18))
                .stroke(path, 1.5 * u, color);
            for [x, y] in markers {
                art = art.rounded_rect([x - 2. * u, y - 2. * u, 4. * u, 4. * u], 2. * u, color);
            }

            let suffix = if i + 1 == n && self.hidden > 0 {
                format!("  +{}", self.hidden)
            } else {
                String::new()
            };
            let width = m.sidebar - 20. * u;
            let title = short(&lane.title, ((width / u - 36.) / 7.) as usize);
            let label = el()
                .key(format!("envelope-{id}-{i}"))
                .absolute(10. * u, bottom - (n - i) as f32 * self.label_pitch - u)
                .size(width, self.label_pitch - u)
                .clip_soft(2. * u)
                .child(
                    p.label(format!("{title}{suffix}"), 10., 650., color)
                        .absolute(4. * u, u),
                );
            let name = format!(
                "{}: {} automation, {} points",
                track.name(),
                lane.title,
                lane.points.len()
            );
            let (editor, focus) = match lane.source {
                Source::Macro(index) => ("rack", format!("macro-lane-{index}")),
                Source::Mix(_) => ("mixer", "auto-mixer".into()),
                Source::Fx(..) => ("track FX", "auto-track".into()),
            };
            let source = lane.source;
            body = body.child(
                label
                    .role("button")
                    .label(format!("{name}. Open {editor} automation"))
                    .focusable(false)
                    .hover_motion(hover_enter(), hover_exit())
                    .fill(color.alpha(0.08))
                    .hover_fill(color.alpha(0.19))
                    .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                        if s.automation.active() {
                            return;
                        }
                        let Some(row) = s.song.doc().tracks().iter().position(|t| t.id() == id)
                        else {
                            return;
                        };
                        s.select_track(row);
                        s.automation = Default::default();
                        match source {
                            Source::Fx(device, desc) => s.automation.open_effect(id, device, desc),
                            Source::Macro(index) => {
                                s.automation.rack = true;
                                s.automation.macro_lanes.index = index - 1;
                            }
                            Source::Mix(kind) => s.automation.mixer = Some(kind),
                        }
                        s.switch(crate::Page::Automation);
                        tx.instant();
                        tx.focus_when_shown(focus.clone(), true);
                    }),
            );
        }
        body.child(
            canvas(art.view_box(m.width, height))
                .key(format!("envelope-curves-{id}"))
                .absolute(m.sidebar, bottom - height - 5. * u)
                .size(m.width, height)
                .clip_soft(0.)
                .a11y_hidden(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{BuiltinKind, edit::DeviceTarget};
    use rune::{Cx, Env, Runtime};

    fn point(tick: i64, value: f64, shape: Shape) -> Point {
        Point { tick, value, shape }
    }

    #[test]
    fn scrolled_strip_holds_steps_to_the_exact_tick_and_samples_curvature() {
        let m = ArrangementDropMetrics {
            sidebar: 192.,
            width: 512.,
            ruler: 30.,
            row_height: 38.,
            first: 0,
            count: 1,
            left: 960.,
            ppt: 0.5,
        };
        let mut lane = Lane {
            title: "M1".into(),
            source: Source::Macro(1),
            points: vec![point(0, 0., Shape::Step), point(1073, 1., Shape::Linear)],
        };
        let (path, markers) = lane.trace(m, 0., 12., 2.);
        assert_eq!(markers, [[56.5, 2.]]);
        assert!(path.windows(2).any(|w| w == [[56.5, 10.], [56.5, 2.]]));
        assert_eq!(path.last(), Some(&[512., 2.]));

        lane.points = vec![
            point(960, 0., Shape::Curved),
            point(1984, 1., Shape::Linear),
        ];
        let (path, _) = lane.trace(m, 0., 12., 2.);
        assert!(path.contains(&[128., 8.75])); // smoothstep(1/4) = 5/32

        lane.points = (0..4096)
            .map(|tick| point(tick, if tick == 997 { 1. } else { 0. }, Shape::Step))
            .collect();
        let (path, markers) = lane.trace(
            ArrangementDropMetrics {
                left: 0.,
                ppt: 0.125,
                ..m
            },
            0.,
            12.,
            2.,
        );
        assert!(path.len() < 460 && markers.is_empty());
        assert!(path.contains(&[124.625, 2.]));
        assert!(path.windows(2).any(|w| w == [[124.75, 2.], [124.75, 10.]]));
    }

    #[test]
    fn compact_strips_preserve_clip_hits_and_open_the_owning_editor() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("envelopes-{}", rizz_core::ProjectId::new()));
        std::fs::create_dir(&dir)?;
        let fixture = crate::Controller::create(&dir.join("song.rizz"))?;
        let mut song = crate::Score::load(&fixture, true)?;
        let track = song.doc().tracks()[0].id();
        let target = DeviceTarget::Track(track);
        let device = song.ctl.insert_builtin(target, 0, BuiltinKind::GainPan)?;
        assert!(lanes(&song.doc().tracks()[0]).is_empty());
        song.ctl.edit_automation(
            target,
            device,
            "pan",
            None,
            Some(point(960, 0., Shape::Linear)),
        )?;
        let rack = song.ctl.add_forge_track("Ballast")?;
        let clip = song.doc().track(rack).unwrap().clips()[0].id();
        song.ctl
            .edit_rack_macro_lane(rack, 3, None, Some(point(480, 0.25, Shape::Curved)))?;
        let group = song.ctl.add_mix_bus(rizz_engine::mix::Role::Group)?;
        song.ctl.edit_mix_automation(
            group,
            MixAutomationLane::Filter,
            None,
            Some(rizz_engine::mix::Point {
                tick: 240,
                value: 800.,
            }),
        )?;
        song.reindex();
        let h = 30. + 38. * song.doc().tracks().len() as f32;
        let doc = song.doc().clone();
        let mut rt = Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut Cx<Studio>| {
                let h = 30. + 38. * s.song.doc().tracks().len() as f32;
                let p = Palette::new(s.style, 1000., h, 1.);
                p.arrangement(s, 1000., h)
            },
            (1000., h),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.settle_all();
        for lane in [rack, track, group] {
            let top = rt.presented(&format!("envelope-{lane}-0")).unwrap().0[1];
            for button in ["M", "S", "R"] {
                let [_, y, _, h] = rt.presented(&format!("lane-{button}-{lane}")).unwrap().0;
                assert!(y + h <= top, "{button} overlaps the envelope action");
            }
        }
        let (x, _) = rt.find(&format!("clip-{clip}")).unwrap();
        let (_, y) = rt.find(&format!("envelope-curves-{rack}")).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(rt.state.selected().map(|c| c.id()), Some(clip));
        assert!(rt.state.page == crate::Page::Arrange);
        rt.click(&format!("envelope-{rack}-0"));
        assert!(rt.state.page == crate::Page::Automation && rt.state.automation.rack);
        assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), rack);
        rt.state.switch(crate::Page::Arrange);
        rt.click(&format!("envelope-{track}-0"));
        assert!(rt.state.page == crate::Page::Automation && !rt.state.automation.rack);
        assert_eq!(rt.state.track, 0);
        rt.state.switch(crate::Page::Arrange);
        rt.click(&format!("envelope-{group}-0"));
        assert!(rt.state.page == crate::Page::Automation);
        assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), group);
        assert_eq!(rt.state.automation.mixer, Some(MixAutomationLane::Filter));
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        drop(rt);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
