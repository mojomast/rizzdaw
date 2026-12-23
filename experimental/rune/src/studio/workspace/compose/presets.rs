//! Factory layouts are generated against the active registry. No factory
//! definition or machine-specific window coordinates come from disk.
use super::*;
use rizz_workspace_model::{DropEdge, PresetError, WorkspacePresetLibrary};

#[derive(Clone, Copy)]
pub struct Recipe {
    pub name: &'static str,
    primary: Panel,
    alongside: Option<Panel>,
    ratio: f32,
    pub height: f32,
    pub browser: bool,
    pub mixer_window: bool,
}

impl Recipe {
    const fn new(name: &'static str, primary: Panel, ratio: f32, height: f32) -> Self {
        Self {
            name,
            primary,
            ratio,
            height,
            browser: false,
            mixer_window: false,
            alongside: None,
        }
    }

    pub fn build(self) -> Option<Compose> {
        let mut lower = Compose::default();
        if let Some(other) = self.alongside {
            if !lower.activate(other)
                || !lower.dock(DropTarget {
                    window: WindowId::MAIN,
                    group: EDITORS,
                    kind: DropZoneKind::Edge(DropEdge::Bottom),
                })
            {
                return None;
            }
        }
        if !lower.activate(self.primary) {
            return None;
        }
        lower.resize(self.ratio, true);
        Some(lower)
    }
}

pub const PRODUCER: &str = "Producer";

pub const FACTORY: [Recipe; 8] = [
    Recipe::new("Compose", Panel::Notes, 0.5, 420.),
    Recipe {
        alongside: Some(Panel::Precision),
        ..Recipe::new("Sound Design", Panel::Oscillator, 0.44, 660.)
    },
    Recipe {
        alongside: Some(Panel::Equalizer),
        ..Recipe::new("Mix", Panel::Routing, 0.68, 590.)
    },
    Recipe::new("Record", Panel::Audio, 0.69, 310.),
    Recipe {
        browser: true,
        ..Recipe::new("Drums", Panel::Drums, 0.72, 570.)
    },
    Recipe {
        alongside: Some(Panel::Automation),
        ..Recipe::new("Master", Panel::Equalizer, 0.66, 610.)
    },
    Recipe {
        mixer_window: true,
        ..Recipe::new("Dual Monitor", Panel::Notes, 0.61, 470.)
    },
    Recipe {
        browser: true,
        mixer_window: true,
        ..Recipe::new(PRODUCER, Panel::Drums, 0.68, 460.)
    },
];

pub fn registry(recipes: impl IntoIterator<Item = Recipe>) -> Option<WorkspacePresetLibrary> {
    let mut library = WorkspacePresetLibrary::new();
    for recipe in recipes {
        let host = recipe.build()?;
        library
            .install_factory(recipe.name, &host.model, &host.catalog)
            .ok()?;
    }
    Some(library)
}

impl Compose {
    pub fn register(
        &self,
        library: &mut WorkspacePresetLibrary,
        name: &str,
    ) -> Result<(), PresetError> {
        library.create_personal(name, &self.model, &self.catalog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_factory_restores_all_owners_and_the_same_active_editors() {
        let mut library = registry(FACTORY).unwrap();
        assert_eq!(library.factory_len(), FACTORY.len());
        for recipe in FACTORY {
            let host = recipe.build().unwrap();
            let mut restored = Compose::default();
            assert!(
                restored.restore(&host.encode().unwrap(), recipe.primary),
                "{}",
                recipe.name
            );
            assert!(restored.mounted(Panel::Forge));
            assert!(restored.mounted(recipe.primary));
            if let Some(other) = recipe.alongside {
                assert!(restored.mounted(other));
            }
            assert!(restored.register(&mut library, recipe.name).is_err());
            for (w, h) in [(960., 200.), (1920., 540.), (2560., 720.)] {
                let result = restored.solution(w, h).unwrap().0;
                assert_eq!(result.panels.len(), Panel::EDITORS.len() + 1);
            }
        }
    }

    #[test]
    fn balancing_nested_splits_is_one_edit_and_repeated_balance_is_inert() {
        let mut host = FACTORY[1].build().unwrap();
        let inner = host
            .solution(1920., 500.)
            .unwrap()
            .0
            .split_groups
            .iter()
            .find(|s| s.group != LOWER)
            .unwrap()
            .group;
        host.resize_group(inner, 0.24, true);
        let revision = host.current().revision();
        host.balance();
        let solution = host.solution(1920., 500.).unwrap().0;
        assert_eq!(
            solution
                .split_group_geometry(WindowId::MAIN, inner)
                .unwrap()
                .ratio_bp,
            5000
        );
        assert!((6666..=6667).contains(&host.ratio_bp()));
        host.balance();
        assert_eq!(host.current().revision(), revision + 1);
    }
}
