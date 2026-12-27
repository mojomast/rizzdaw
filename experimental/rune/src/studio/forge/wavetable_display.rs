//! Source cycle only. Each of the editor's two existing frame workers also
//! resolves a private compiled bank. No render-plan or voice state is read.

use super::Cache;
use rizz_dsp::forge::{
    recipes::Recipe,
    tables::{CYCLE, TableBank},
};
use rizz_engine::{forge_node::Bank, forge_patch::RecipeBanks};
use rizz_vm::forge::{Draft, analysis::Frames, oscillator::oscillator_key};
use rizzdaw_rune::design::{CAPTION, Tokens};
use rune::{El, Shape, canvas, col, text};
use std::{cell::RefCell, ops::Deref, sync::Arc};

type Cycle = (f32, Arc<[f32]>);

pub(super) struct Prepared {
    frames: Frames,
    bank: Option<Bank>,
    cycle: RefCell<Option<Cycle>>,
}

// The workspace inspector still consumes the VM's uncompiled recipe frames.
impl Deref for Prepared {
    type Target = Frames;

    fn deref(&self) -> &Frames {
        &self.frames
    }
}

impl Prepared {
    pub(super) fn build(recipe: &'static Recipe) -> Self {
        Self {
            frames: Frames::build(recipe),
            bank: RecipeBanks::default().resolve(recipe.name),
            cycle: RefCell::default(),
        }
    }

    pub(super) fn matches_table(&self, draft: &Draft, n: usize) -> bool {
        oscillator_key(n, "table")
            .and_then(|key| draft.value(key))
            .is_some_and(|name| name.as_str() == Some(self.name))
    }

    fn samples_at(&self, draft: &Draft, n: usize) -> Option<Cycle> {
        let position = draft.plain(oscillator_key(n, "pos")?)?;
        if !self.matches_table(draft, n) || !(0.0..=1.0).contains(&position) {
            return None;
        }
        let bank = self.bank.as_ref()?;
        let position = position as f32;
        let mut cache = self.cycle.try_borrow_mut().ok()?;
        if cache.as_ref().is_none_or(|(p, _)| *p != position) {
            // Half a cell per sample selects the richest compiled mip. Read
            // every integer phase cell, with no display gain or normalization.
            let rate = 0.5 / CYCLE as f64;
            let samples: Arc<[f32]> = (0..CYCLE)
                .map(|i| bank.sample(i as f64 / CYCLE as f64, position, rate))
                .collect();
            if !samples.iter().all(|v| v.is_finite()) {
                return None;
            }
            *cache = Some((position, samples));
        }
        cache.clone()
    }
}

impl Cache {
    /// The enclosing oscillator strip retains its drag transaction and label.
    pub(in crate::forge) fn waveform(
        &self,
        draft: &Draft,
        n: usize,
        t: Tokens,
        (w, h): (f32, f32),
    ) -> El {
        let source = n
            .checked_sub(1)
            .and_then(|i| self.frames.get(i))
            .and_then(Option::as_ref);
        let Some((position, samples)) = source.and_then(|s| s.samples_at(draft, n)) else {
            let waiting = n
                .checked_sub(1)
                .and_then(|i| self.workers.get(i))
                .is_some_and(Option::is_some);
            return text(if waiting {
                "Preparing table…"
            } else {
                "Wavetable unavailable"
            })
            .key(format!("forge-osc{n}-unavailable"))
            .font(CAPTION)
            .color(if waiting { t.secondary } else { t.warning })
            .size(w, h);
        };
        let height = h - 18.;
        let mid = height * 0.5;
        let x = |phase: f32| 3. + phase * (w - 6.);
        let mut plot = Shape::new()
            .rect([0., 0., w, height], t.background)
            .rect([3., mid - 0.5, w - 6., 1.], t.text.alpha(0.28));
        for phase in [0.25, 0.5, 0.75] {
            plot = plot.rect([x(phase), 0., 1., height], t.text.alpha(0.12));
        }
        // Close the periodic boundary with cell zero at phase one.
        let points: Vec<_> = (0..=CYCLE)
            .map(|i| {
                [
                    x(i as f32 / CYCLE as f32),
                    mid - samples[i % CYCLE] * (mid - 3.),
                ]
            })
            .collect();
        let line = plot.stroke(points, 1.8, t.accent);
        col()
            .key(format!("forge-osc{n}-compiled-cycle"))
            .size(w, h)
            .child(
                text(format!(
                    "Source · {:.1}% · before warp and modulation",
                    position * 100.
                ))
                .size(w, 18.)
                .font(CAPTION)
                .color(t.secondary)
                .truncate(),
            )
            .child(
                canvas(line.view_box(w, height))
                    .size(w, height)
                    .a11y_hidden(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{DeviceId, TrackId};
    use rizz_dsp::forge::recipes;
    use rizz_vm::forge::Target;
    use serde_json::json;

    #[test]
    fn stale_completion_schedules_latest_table_and_uses_latest_position() {
        use crate::forge::viz::maintain;
        use std::time::{Duration, Instant};
        let mut draft = Draft::new(
            Target {
                track: TrackId::new(),
                slot: DeviceId::new(),
                revision: 1,
            },
            json!({"version":1, "set":{"osc1.table":"Basic"}}),
        )
        .unwrap();
        let mut cache = Cache::default();
        let finish = |cache: &Cache| {
            let deadline = Instant::now() + Duration::from_secs(10);
            let worker = cache.workers[0].as_ref().unwrap();
            while !worker.is_finished() {
                assert!(Instant::now() < deadline, "table worker stalled");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        maintain(&mut cache, &draft, "osc1");
        draft.set("osc1.table", json!("Felt Tooth")).unwrap();
        draft.set("osc1.table", json!("Quiet Nave")).unwrap();
        finish(&cache);
        assert!(maintain(&mut cache, &draft, "osc1"));
        assert!(cache.frames[0].is_none() && cache.waiting());
        draft.set_plain("osc1.pos", 0.3125).unwrap();
        finish(&cache);
        assert!(maintain(&mut cache, &draft, "osc1"));
        assert!(!cache.waiting());
        let table = cache.frames[0].as_ref().unwrap();
        assert_eq!(table.name, "Quiet Nave");
        assert_eq!(table.samples_at(&draft, 1).unwrap().0, 0.3125);
        assert!(cache.frames[1].is_none());
    }

    #[test]
    fn compiled_cycle_follows_fractional_draft_position_and_refuses_stale_banks() {
        let mut draft = Draft::new(
            Target {
                track: TrackId::new(),
                slot: DeviceId::new(),
                revision: 1,
            },
            json!({"version":1, "set":{"osc2.table":"Basic", "osc2.pos":0.6875}}),
        )
        .unwrap();
        let mut source = Prepared::build(recipes::find("Basic").unwrap());
        let (position, cycle) = source.samples_at(&draft, 2).unwrap();
        assert_eq!(position, 0.6875);
        assert_eq!(cycle.len(), 2048);
        // Position 5.5 of nine original frames, independent of mip storage.
        for ((&v, a), b) in cycle
            .iter()
            .zip(source.samples(0.625))
            .zip(source.samples(0.75))
        {
            assert!((v - (a + b) * 0.5).abs() < 1e-6);
        }
        assert!(Arc::ptr_eq(
            &cycle,
            &source.samples_at(&draft, 2).unwrap().1
        ));
        draft.set_plain("osc2.pos", 0.).unwrap();
        assert_ne!(cycle, source.samples_at(&draft, 2).unwrap().1);
        draft.set("osc2.table", json!("Quiet Nave")).unwrap();
        assert!(source.samples_at(&draft, 2).is_none());
        draft.set("osc2.table", json!("Basic")).unwrap();
        source.bank = None;
        assert!(source.samples_at(&draft, 2).is_none());
    }
}
