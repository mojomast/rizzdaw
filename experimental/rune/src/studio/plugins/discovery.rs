//! Local navigation over the validated bank. Indices are only for display;
//! gestures and pins always bind the original host parameter ID.
use super::super::Palette;
use super::{
    GenericParam, Inspector, PluginInstanceId, ProjectId, Snapshot, Studio, Target, selected,
};
use rune::{El, TextEdit, TextStyle, el, text_input};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Discovery {
    owner: Option<(ProjectId, PluginInstanceId)>,
    pins: HashSet<(PluginInstanceId, u32)>,
    search: TextEdit,
    terms: Vec<String>,
    pub(super) visible: Vec<usize>,
}

impl Discovery {
    pub(super) fn index(&mut self, target: Target, rows: &[GenericParam]) {
        let owner = (target.session, target.instance);
        if self.owner != Some(owner) {
            if self
                .owner
                .is_none_or(|(session, _)| session != target.session)
            {
                self.pins.clear();
            }
            self.search = TextEdit::default();
            self.owner = Some(owner);
        }
        self.terms = rows
            .iter()
            .map(|row| {
                format!("{} {} #{}", row.info.name, row.info.module, row.info.id).to_lowercase()
            })
            .collect();
        self.filter(target, rows);
    }

    fn filter(&mut self, target: Target, rows: &[GenericParam]) {
        let query = self.search.text.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        self.visible.clear();
        self.visible
            .extend(rows.iter().enumerate().filter_map(|(i, row)| {
                words
                    .iter()
                    .all(|word| match word.strip_prefix('#') {
                        Some(id) => id.parse::<u32>() == Ok(row.info.id),
                        None => self.terms[i].contains(*word),
                    })
                    .then_some(i)
            }));
        // Stable within each group: follow the plugin's order after rescans.
        self.visible
            .sort_by_key(|&i| !self.pins.contains(&(target.instance, rows[i].info.id)));
    }
}

impl Inspector {
    pub(super) fn projected(&self) -> impl Iterator<Item = &GenericParam> {
        self.discovery.visible.iter().map(move |&i| &self.rows[i])
    }

    fn refilter(&mut self, target: Target) {
        self.discovery.filter(target, &self.rows);
        // Retire value, point and paging callbacks even if a later search
        // returns to the exact same row without an intervening host poll.
        self.generation = self.generation.wrapping_add(1);
    }

    fn toggle_pin(&mut self, target: Target, generation: u64, id: u32) -> bool {
        if self.target != Some(target) || self.generation != generation {
            return false;
        }
        let address = (target.instance, id);
        if !self.discovery.pins.remove(&address) {
            self.discovery.pins.insert(address);
        }
        self.refilter(target);
        true
    }
}

fn current(s: &Studio, target: Target) -> bool {
    selected(s) == Some(target) && s.plugins.inspector.target == Some(target)
}

impl Snapshot<'_> {
    pub fn search(&self, s: &Studio, p: &Palette, width: f32) -> El {
        let target = self.target;
        let u = p.scale;
        let edit = &s.plugins.inspector.discovery.search;
        let key = format!("param-{}-{}-find", target.instance, target.stamp.activation);
        let field = text_input(edit, TextStyle::new(13. * u, 500.))
            .key(key.clone())
            .single_line()
            .placeholder("Find", p.dim)
            .label("Find plugin parameters by name, module or #ID")
            .help("Search name and module, or enter an exact ID such as #42")
            .size((width - 32.) * u, 28. * u)
            .padding(5. * u)
            .fill(p.bg)
            .color(p.ink)
            .focus_ring(2., 1., p.accent)
            .on_edit_opt(move |s: &mut Studio| {
                if !current(s, target) {
                    return None;
                }
                Some(&mut s.plugins.inspector.discovery.search)
            })
            .on_input_change(move |s: &mut Studio, _| {
                if current(s, target) {
                    s.plugins.inspector.refilter(target);
                    s.plugins.param = 0;
                }
            });
        el().size(width * u, 28. * u).child(field).child(
            p.control(&format!("{key}-clear"), "×", 28., false, move |s| {
                if current(s, target) {
                    s.plugins.inspector.discovery.search = TextEdit::default();
                    s.plugins.inspector.refilter(target);
                    s.plugins.param = 0;
                }
            })
            .press_on_return()
            .disabled(edit.text.is_empty())
            .label("Clear parameter search")
            .absolute((width - 28.) * u, 0.),
        )
    }

    pub fn pin(&self, s: &Studio, p: &Palette, row: &GenericParam) -> El {
        let target = self.target;
        let generation = self.generation;
        let id = row.info.id;
        let address = (target.instance, id);
        let pinned = s.plugins.inspector.discovery.pins.contains(&address);
        let action = if pinned { "Unpin" } else { "Pin first" };
        let hint = format!("{action} · {} · #{id}", row.info.name);
        p.control(
            &format!("param-{}-{id}-{generation}-pin", target.instance),
            "Pin",
            28.,
            pinned,
            move |s| {
                if current(s, target) && s.plugins.inspector.toggle_pin(target, generation, id) {
                    s.plugins.param = 0;
                }
            },
        )
        .press_on_return()
        .label(hint.clone())
        .help(hint)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        bridge_qualification::begin,
        tests::{gain, target},
    };
    use super::*;
    use std::time::{Duration, Instant};

    fn find(state: &mut Inspector, text: &str) {
        state.discovery.search = TextEdit::new(text);
        state.refilter(state.target.unwrap());
    }

    #[test]
    fn search_keeps_original_readback_and_retires_old_actions_even_after_clear() {
        let mut state = Inspector::default();
        let owner = target();
        let now = Instant::now();
        let mut rows: Vec<_> = (1..=1500).map(gain).collect();
        rows[41].info.module = "Right Output".into();
        rows[41].value_text = Some("Unity".into());
        rows[419].info.module = "Right Output".into();
        rows[419].info.is_read_only = true;
        rows[420].info.is_hidden = true;
        assert!(state.refresh(Some(owner), now, |_| Ok(rows.clone())));
        let held = begin(&state, 42);
        find(&mut state, "output GAIN right");
        assert_eq!(
            state.projected().map(|p| p.info.id).collect::<Vec<_>>(),
            [42, 420]
        );
        find(&mut state, "#42");
        assert_eq!(state.discovery.visible.len(), 1);
        assert_eq!(state.projected().next(), Some(&rows[41]));
        find(&mut state, "#421");
        assert!(state.discovery.visible.is_empty());
        find(&mut state, "");
        assert_eq!(state.discovery.visible.len(), 1499);
        assert!(!held.current(&state));
        assert!(!state.toggle_pin(owner, held.generation, 42));
        assert!(begin(&state, 42).current(&state));
        // Filtering must never mask an ambiguous ID at the host boundary.
        find(&mut state, "#42");
        rows[420].info.id = 420;
        assert!(state.refresh(Some(owner), now + Duration::from_secs(1), |_| Ok(rows)));
        assert!(state.error.is_some());
        assert!(state.discovery.visible.is_empty());
    }

    #[test]
    fn pins_follow_id_across_reorder_and_restart_but_not_sibling_or_new_session() {
        let mut state = Inspector::default();
        let a = target();
        let mut now = Instant::now();
        let mut show = |state: &mut Inspector, target, ids: [u32; 3]| {
            now += Duration::from_secs(1);
            assert!(state.refresh(Some(target), now, |_| Ok(
                ids.into_iter().map(gain).collect()
            )));
            state.projected().map(|p| p.info.id).collect::<Vec<_>>()
        };
        assert_eq!(show(&mut state, a, [1, 2, 3]), [1, 2, 3]);
        assert!(state.toggle_pin(a, state.generation, 3));
        assert_eq!(show(&mut state, a, [2, 3, 1]), [3, 2, 1]);
        let b = Target {
            instance: PluginInstanceId::new(),
            ..a
        };
        assert_eq!(show(&mut state, b, [1, 2, 3]), [1, 2, 3]);
        let mut restarted = a;
        restarted.stamp.activation += 1;
        assert_eq!(show(&mut state, restarted, [1, 2, 3]), [3, 1, 2]);
        let other = Target {
            session: ProjectId::new(),
            ..a
        };
        assert_eq!(show(&mut state, other, [1, 2, 3]), [1, 2, 3]);
    }

    #[test]
    #[ignore = "requires RIZZ_TEST_PLUGIN pointing to the project-owned CLAP fixture"]
    fn filtering_live_rows_retires_old_point_and_value_callbacks() -> anyhow::Result<()> {
        use super::super::{
            Point, Shape,
            bridge_qualification::{pair, select_gain},
            snapshot,
        };
        let (mut s, a, _) = pair()?;
        let held = select_gain(&mut s, a);
        let before = s.song.doc().clone();
        let revision = s.song.ctl.document_revision();
        s.position = 960;
        find(&mut s.plugins.inspector, "#4");
        let bank = snapshot(&s).unwrap();
        assert_eq!(bank.visible.len(), 1);
        assert!(bank.rows[bank.visible[0]].info.is_read_only);
        find(&mut s.plugins.inspector, "gain");
        let bank = snapshot(&s).unwrap();
        assert_eq!(bank.visible.len(), 1);
        let gain = &bank.rows[bank.visible[0]];
        assert_eq!(gain, &held.before);
        assert!(bank.begin(gain).current(&s.plugins.inspector));
        held.point(
            &mut s,
            960,
            None,
            Some(Point {
                tick: 960,
                value: 1.,
                shape: Shape::Linear,
            }),
        );
        assert!(held.commit(&mut s, 0.125).is_none());
        assert!(!s.song.ctl.plugin_changes_pending());
        assert_eq!(s.song.ctl.document_revision(), revision);
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        Ok(())
    }
}
